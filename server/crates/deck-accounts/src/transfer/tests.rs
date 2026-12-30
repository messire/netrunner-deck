use super::*;
use std::time::Duration;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "deck-transfer-{name}-{}-{}-{}",
        std::process::id(),
        crate::now_ms(),
        crate::random_id().unwrap()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    // As git tells it: on Windows the folder for temporary files may be given by its short name.
    let long = std::fs::canonicalize(&dir).unwrap();
    match long.to_string_lossy().strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => dir,
    }
}

fn places(root: &Path) -> Places {
    Places {
        work: root.join("work"),
        claude_home: root.join(".claude"),
        worktrees: root.join("worktrees"),
        removable: Some(root.to_path_buf()),
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    git_text(dir, args).unwrap()
}

fn commit(dir: &Path, msg: &str) {
    git(dir, &["add", "-A"]);
    git(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "-m",
            msg,
        ],
    );
}

fn wait(t: &Transfer, job: &str) -> Value {
    for _ in 0..600 {
        let s = t.status(job).unwrap();
        if s["state"] != json!("running") {
            return s;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("job {job} did not end");
}

/// Export on `from`, relay in small chunks as Deck does, import on `to`.
fn relay(
    from: &Transfer,
    export: &Value,
    to: &Transfer,
    kind: &str,
    target: Option<PathBuf>,
    on_conflict: &str,
) -> Value {
    let job = from.export_start(export).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let packed = wait(from, &job);
    assert_eq!(packed["state"], json!("done"), "{packed}");
    let size = packed["size"].as_u64().unwrap();
    let imp = to.import_start_at(kind, target).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let mut offset = 0u64;
    loop {
        let chunk = from
            .export_read(&json!({ "job": job, "offset": offset, "length": 1000 }))
            .unwrap();
        let data = chunk["data"].as_str().unwrap();
        let n = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap()
            .len() as u64;
        to.import_write(&json!({ "job": imp, "offset": offset, "data": data }))
            .unwrap();
        offset += n;
        if chunk["eof"] == json!(true) {
            break;
        }
    }
    assert_eq!(offset, size);
    // A chunk out of order is refused.
    assert!(to
        .import_write(&json!({ "job": imp, "offset": 1, "data": "" }))
        .is_err());
    to.import_commit(&json!({ "job": imp, "size": size, "on_conflict": on_conflict }))
        .unwrap();
    let done = wait(to, &imp);
    from.finish(&job).unwrap();
    assert!(!from.pack_path(&job).exists(), "the pack goes once relayed");
    done
}

#[test]
fn claude_folder_names_and_branch_slugs() {
    assert_eq!(project_dir_name("/home/me/atlas"), "-home-me-atlas");
    assert_eq!(
        project_dir_name(r"C:\Work\1.tools\deck"),
        "C--Work-1-tools-deck"
    );
    assert_eq!(branch_slug("feat/Clone UI"), "feat-clone-ui");
    assert_eq!(branch_slug("///"), "worktree");
}

#[test]
fn old_paths_become_new_ones() {
    let map = PathMap::new(&[
        (r"C:\Workspace\atlas".into(), "/home/me/atlas".into()),
        ("C:/w/atlas-feat".into(), "/home/me/wt/feat".into()),
    ]);
    let sep = std::path::MAIN_SEPARATOR;
    let sub = |s: &str| {
        if cfg!(windows) {
            s.replace('/', "\\")
        } else {
            s.to_string()
        }
    };
    assert_eq!(
        map.rewrite(r"C:\Workspace\atlas").as_deref(),
        Some(sub("/home/me/atlas").as_str())
    );
    assert_eq!(
        map.rewrite(r"C:\Workspace\atlas\src\a.rs"),
        Some(sub("/home/me/atlas/src/a.rs"))
    );
    assert_eq!(
        map.rewrite("c:/Workspace/atlas/x"),
        Some(sub("/home/me/atlas/x"))
    );
    // Inside a longer text only the folder is replaced.
    assert_eq!(
        map.rewrite(r"cd C:\Workspace\atlas && ls").as_deref(),
        Some(r"cd /home/me/atlas && ls")
    );
    // atlas2 is another folder.
    assert_eq!(map.rewrite(r"C:\Workspace\atlas2"), None);
    assert_eq!(map.rewrite("nothing here"), None);
    let _ = sep;
    let line = json!({"type": "user", "cwd": r"C:\Workspace\atlas", "message": {"content": [{"text": r"open C:\Workspace\atlas\a"}]}, "n": 1}).to_string();
    let out: Value = serde_json::from_str(&map.rewrite_line(&line)).unwrap();
    assert_eq!(out["cwd"], json!(sub("/home/me/atlas")));
    assert_eq!(
        out["message"]["content"][0]["text"],
        json!(r"open /home/me/atlas\a")
    );
    assert_eq!(out["n"], json!(1));
    assert_eq!(map.rewrite_line("not json"), "not json");
    assert_eq!(map.rewrite_jsonl("{\"a\":1}\r\n\nx\n"), "{\"a\":1}\n\nx\n");
}

#[test]
fn only_harness_items_travel() {
    for ok in [
        "CLAUDE.md",
        "skills/deploy",
        "agents/reviewer.md",
        "commands/git/sync.md",
        "rules/style.md",
        "output-styles/terse.md",
    ] {
        assert!(harness_item_ok(ok), "{ok}");
    }
    for bad in [
        ".credentials.json",
        "settings.json",
        "settings.local.json",
        "projects/x/y.jsonl",
        "accounts",
        ".claude.json",
        "skills",
        "skills/../.credentials.json",
        "/etc/passwd",
        "CLAUDE.md/x",
        "todos/a.json",
        "skills/x/.env",
        "plugins/x",
    ] {
        assert!(!harness_item_ok(bad), "{bad}");
    }
}

#[test]
fn worktree_lists_are_read() {
    let w = parse_worktrees("worktree /r\nHEAD abc\nbranch refs/heads/main\n\nworktree /wt/feat\nHEAD def\nbranch refs/heads/feat/x\n\nworktree /wt/d\nHEAD 123\ndetached\n");
    assert_eq!(
        w,
        vec![
            Worktree {
                path: "/r".into(),
                branch: Some("main".into()),
                head: Some("abc".into()),
                bare: false,
            },
            Worktree {
                path: "/wt/feat".into(),
                branch: Some("feat/x".into()),
                head: Some("def".into()),
                bare: false,
            },
            Worktree {
                path: "/wt/d".into(),
                branch: None,
                head: Some("123".into()),
                bare: false,
            },
        ]
    );
}

const SID: &str = "0b9c8f3e-1234-4abc-9def-001122334455";

/// A repository with a linked worktree, uncommitted changes, untracked and
/// ignored files and a Claude session, moved to another "machine".
#[test]
fn a_repository_with_its_worktrees_and_sessions_moves() {
    let src_root = temp("src");
    let dst_root = temp("dst");
    let src = Transfer::new(places(&src_root));
    let dst = Transfer::new(places(&dst_root));
    let repo = src_root.join("atlas");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(
        &repo,
        &["remote", "add", "origin", "https://example.com/o/atlas.git"],
    );
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    std::fs::write(
        repo.join(".gitignore"),
        "build/\n.claude/settings.local.json\n",
    )
    .unwrap();
    commit(&repo, "first");
    let feat = src_root.join("wt-feat");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/x",
            &feat.to_string_lossy(),
        ],
    );
    // Uncommitted work in both checkouts.
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(repo.join("new.txt"), "untracked\n").unwrap();
    std::fs::create_dir_all(repo.join("build")).unwrap();
    std::fs::write(repo.join("build").join("out.bin"), "ignored").unwrap();
    std::fs::create_dir_all(repo.join(".claude")).unwrap();
    std::fs::write(repo.join(".claude").join("settings.local.json"), "{}").unwrap();
    std::fs::write(feat.join("feat.txt"), "feat work\n").unwrap();
    git(&feat, &["add", "feat.txt"]);
    // A session that ran in the main checkout.
    let proj = src_root
        .join(".claude")
        .join("projects")
        .join(project_dir_name(&repo.to_string_lossy()));
    std::fs::create_dir_all(proj.join(SID).join("subagents")).unwrap();
    let line = json!({"type": "user", "cwd": repo.to_string_lossy(), "sessionId": SID}).to_string();
    std::fs::write(proj.join(format!("{SID}.jsonl")), format!("{line}\n")).unwrap();
    std::fs::write(
        proj.join(SID).join("subagents").join("a.jsonl"),
        format!("{line}\n"),
    )
    .unwrap();

    let top = git(&repo, &["rev-parse", "--show-toplevel"]);
    let feat_top = git(&feat, &["rev-parse", "--show-toplevel"]);
    let export = json!({
        "kind": "repo", "repo": top, "whole": false,
        "worktrees": [{ "path": top, "branch": "main" }, { "path": feat_top, "branch": "feat/x" }],
        "sessions": [{ "session_id": SID, "cwd": repo.to_string_lossy() }],
    });
    let target = dst_root.join("atlas");
    let done = relay(&src, &export, &dst, "repo", Some(target.clone()), "skip");
    assert_eq!(done["state"], json!("done"), "{done}");

    // History, branch, remote, uncommitted and untracked work.
    assert_eq!(
        std::fs::read_to_string(target.join("a.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "one\ntwo\n"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("new.txt")).unwrap(),
        "untracked\n"
    );
    assert!(
        !target.join("build").exists(),
        "ignored build output stays behind"
    );
    assert!(
        target.join(".claude").join("settings.local.json").is_file(),
        "the repo's harness comes along"
    );
    assert_eq!(
        git(&target, &["remote", "get-url", "origin"]),
        "https://example.com/o/atlas.git"
    );
    assert_eq!(git(&target, &["log", "--format=%s", "main"]), "first");
    let wts = done["worktrees"].as_array().unwrap();
    assert_eq!(wts.len(), 2);
    let feat_new = PathBuf::from(wts[1]["path"].as_str().unwrap());
    assert!(
        feat_new.starts_with(dst_root.join("worktrees").join("atlas")),
        "{}",
        feat_new.display()
    );
    assert_eq!(
        std::fs::read_to_string(feat_new.join("feat.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "feat work\n"
    );
    assert_eq!(
        git(&feat_new, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "feat/x"
    );

    // The session sits under the new folder's name with the new cwd inside.
    let new_cwd = done["sessions"][0]["cwd"].as_str().unwrap().to_string();
    assert_eq!(new_cwd, target.to_string_lossy());
    let moved = dst_root
        .join(".claude")
        .join("projects")
        .join(project_dir_name(&new_cwd));
    let text = std::fs::read_to_string(moved.join(format!("{SID}.jsonl"))).unwrap();
    let v: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(v["cwd"], json!(new_cwd));
    assert!(moved.join(SID).join("subagents").join("a.jsonl").is_file());

    // MOVE: the source removes the worktree, its branch and the session; the main checkout stays.
    let rm = src
        .remove_start(&json!({ "kind": "repo", "repo": top, "whole": false,
            "worktrees": [{ "path": top }, { "path": feat_top }], "sessions": [SID] }))
        .unwrap();
    let removed = wait(&src, rm["job"].as_str().unwrap());
    assert_eq!(removed["state"], json!("done"), "{removed}");
    assert!(!feat.exists());
    assert!(repo.join("a.txt").exists());
    assert!(git(&repo, &["branch", "--list", "feat/x"]).is_empty());
    assert!(!proj.join(format!("{SID}.jsonl")).exists());

    // A folder taken by something that is not a repository is refused.
    let taken = dst_root.join("notes");
    std::fs::create_dir_all(&taken).unwrap();
    std::fs::write(taken.join("x.md"), "x").unwrap();
    assert!(dst
        .import_start_at("repo", Some(taken))
        .unwrap_err()
        .contains("already taken"));

    // The whole repository goes too.
    let rm = src
        .remove_start(&json!({ "kind": "repo", "repo": top, "whole": true }))
        .unwrap();
    assert_eq!(
        wait(&src, rm["job"].as_str().unwrap())["state"],
        json!("done")
    );
    assert!(!repo.exists());

    let _ = std::fs::remove_dir_all(&src_root);
    let _ = std::fs::remove_dir_all(&dst_root);
}

#[test]
fn a_whole_repository_without_commits_copies() {
    let src_root = temp("src0");
    let dst_root = temp("dst0");
    let src = Transfer::new(places(&src_root));
    let dst = Transfer::new(places(&dst_root));
    let repo = src_root.join("fresh");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("draft.md"), "draft").unwrap();
    let top = git(&repo, &["rev-parse", "--show-toplevel"]);
    let target = dst_root.join("fresh");
    let done = relay(
        &src,
        &json!({ "kind": "repo", "repo": top, "whole": true }),
        &dst,
        "repo",
        Some(target.clone()),
        "skip",
    );
    assert_eq!(done["state"], json!("done"), "{done}");
    assert_eq!(
        std::fs::read_to_string(target.join("draft.md")).unwrap(),
        "draft"
    );
    assert!(
        repo.join("draft.md").exists(),
        "a copy leaves the source as it is"
    );
    let _ = std::fs::remove_dir_all(&src_root);
    let _ = std::fs::remove_dir_all(&dst_root);
}

#[test]
fn personal_harness_items_copy_with_a_conflict_choice() {
    let src_root = temp("hsrc");
    let dst_root = temp("hdst");
    let src = Transfer::new(places(&src_root));
    let dst = Transfer::new(places(&dst_root));
    let home = src_root.join(".claude");
    std::fs::create_dir_all(home.join("skills").join("deploy")).unwrap();
    std::fs::write(
        home.join("skills").join("deploy").join("SKILL.md"),
        "new skill",
    )
    .unwrap();
    std::fs::create_dir_all(home.join("agents")).unwrap();
    std::fs::write(home.join("agents").join("reviewer.md"), "new agent").unwrap();
    std::fs::write(home.join("CLAUDE.md"), "new rules").unwrap();
    std::fs::write(home.join(".credentials.json"), "secret").unwrap();
    let there = dst_root.join(".claude");
    std::fs::create_dir_all(there.join("agents")).unwrap();
    std::fs::write(there.join("agents").join("reviewer.md"), "old agent").unwrap();
    std::fs::write(there.join("CLAUDE.md"), "old rules").unwrap();
    let items = json!(["skills/deploy", "agents/reviewer.md", "CLAUDE.md"]);

    // So is what this machine learned, and nothing asks for it by itself (#140).
    for folder in ["catalog", "kits"] {
        let item = home.join(folder).join("learned").join("l-1");
        std::fs::create_dir_all(&item).unwrap();
        std::fs::write(item.join("item.json"), "learned here").unwrap();
        for name in [
            folder.to_string(),
            format!("{folder}/learned/l-1/item.json"),
        ] {
            assert!(!harness_item_ok(&name));
            let export = json!({ "kind": "harness", "items": [name] });
            let job = src.export_start(&export).unwrap();
            let end = wait(&src, job["job"].as_str().unwrap());
            assert_eq!(end["state"], json!("failed"), "{end}");
        }
    }

    // Credentials are refused outright.
    let bad = src
        .export_start(&json!({ "kind": "harness", "items": [".credentials.json"] }))
        .unwrap();
    assert_eq!(
        wait(&src, bad["job"].as_str().unwrap())["state"],
        json!("failed")
    );

    let conflicts = dst.conflicts(&json!({ "items": items })).unwrap();
    assert_eq!(
        conflicts["existing"],
        json!(["agents/reviewer.md", "CLAUDE.md"])
    );

    let done = relay(
        &src,
        &json!({ "kind": "harness", "items": items }),
        &dst,
        "harness",
        None,
        "skip",
    );
    assert_eq!(done["state"], json!("done"), "{done}");
    assert_eq!(
        std::fs::read_to_string(there.join("skills/deploy/SKILL.md")).unwrap(),
        "new skill"
    );
    assert!(!there.join("catalog").exists() && !there.join("kits").exists());
    assert_eq!(
        std::fs::read_to_string(there.join("CLAUDE.md")).unwrap(),
        "old rules"
    );
    assert_eq!(done["skipped"], json!(["agents/reviewer.md", "CLAUDE.md"]));

    let done = relay(
        &src,
        &json!({ "kind": "harness", "items": items }),
        &dst,
        "harness",
        None,
        "keep_both",
    );
    assert_eq!(
        std::fs::read_to_string(there.join("agents/reviewer-2.md")).unwrap(),
        "new agent"
    );
    assert_eq!(
        std::fs::read_to_string(there.join("agents/reviewer.md")).unwrap(),
        "old agent"
    );
    assert!(there.join("skills/deploy-2/SKILL.md").is_file());
    assert_eq!(done["renamed"].as_array().unwrap().len(), 3);

    relay(
        &src,
        &json!({ "kind": "harness", "items": items }),
        &dst,
        "harness",
        None,
        "overwrite",
    );
    assert_eq!(
        std::fs::read_to_string(there.join("CLAUDE.md")).unwrap(),
        "new rules"
    );
    assert!(!there.join(".credentials.json").exists());

    // MOVE: the items leave the source; credentials are never touched.
    let rm = src
        .remove_start(&json!({ "kind": "harness", "items": items }))
        .unwrap();
    assert_eq!(
        wait(&src, rm["job"].as_str().unwrap())["state"],
        json!("done")
    );
    assert!(!home.join("skills/deploy").exists() && !home.join("CLAUDE.md").exists());
    assert!(home.join(".credentials.json").exists());
    let _ = std::fs::remove_dir_all(&src_root);
    let _ = std::fs::remove_dir_all(&dst_root);
}

/// A link inside a skill does not travel: the export says which item is not whole.
#[cfg(unix)]
#[test]
fn a_harness_item_with_a_link_inside_is_told() {
    let root = temp("hlink");
    let t = Transfer::new(places(&root));
    let skills = root.join(".claude/skills");
    for name in ["whole", "linked"] {
        std::fs::create_dir_all(skills.join(name).join("docs")).unwrap();
        std::fs::write(skills.join(name).join("SKILL.md"), "text").unwrap();
    }
    std::fs::write(root.join("shared.md"), "shared").unwrap();
    std::os::unix::fs::symlink(root.join("shared.md"), skills.join("linked/docs/shared.md"))
        .unwrap();
    let items = json!(["skills/whole", "skills/linked", "skills/none"]);
    let job = t
        .export_start(&json!({ "kind": "harness", "items": items }))
        .unwrap();
    let packed = wait(&t, job["job"].as_str().unwrap());
    assert_eq!(packed["state"], json!("done"), "{packed}");
    assert_eq!(packed["incomplete"], json!(["skills/linked"]));
    let _ = std::fs::remove_dir_all(&root);
}

/// A branch sent to a machine that already has the repository joins it as a
/// worktree in that server's worktrees folder; the checkout there is untouched.
#[test]
fn a_branch_joins_the_same_repository_already_there() {
    let src_root = temp("jsrc");
    let dst_root = temp("jdst");
    let src = Transfer::new(places(&src_root));
    let dst = Transfer::new(places(&dst_root));
    let repo = src_root.join("atlas");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    commit(&repo, "first");
    let top = git(&repo, &["rev-parse", "--show-toplevel"]);
    // The target got the whole repository earlier, and has local work on main.
    let target = dst_root.join("atlas");
    let first = relay(
        &src,
        &json!({ "kind": "repo", "repo": top, "whole": true }),
        &dst,
        "repo",
        Some(target.clone()),
        "skip",
    );
    assert_eq!(first["state"], json!("done"), "{first}");
    std::fs::write(target.join("local.txt"), "mine\n").unwrap();
    // A new branch on the source, with a session.
    let feat = src_root.join("wt-feat");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/y",
            &feat.to_string_lossy(),
        ],
    );
    std::fs::write(feat.join("f.txt"), "feat\n").unwrap();
    commit(&feat, "feat");
    std::fs::write(feat.join("wip.txt"), "wip\n").unwrap();
    let proj = src_root
        .join(".claude")
        .join("projects")
        .join(project_dir_name(&feat.to_string_lossy()));
    std::fs::create_dir_all(&proj).unwrap();
    let line = json!({"type": "user", "cwd": feat.to_string_lossy()}).to_string();
    std::fs::write(proj.join(format!("{SID}.jsonl")), format!("{line}\n")).unwrap();
    let feat_top = git(&feat, &["rev-parse", "--show-toplevel"]);
    let export = json!({
        "kind": "repo", "repo": top, "whole": false,
        "worktrees": [{ "path": feat_top, "branch": "feat/y" }],
        "sessions": [{ "session_id": SID, "cwd": feat.to_string_lossy() }],
    });
    // Herdr's worktrees folder on the target.
    let herdr_wt = dst_root.join("herdr-worktrees");
    let job = src.export_start(&export).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let size = wait(&src, &job)["size"].as_u64().unwrap();
    let imp = dst
        .import_start_with("repo", Some(target.clone()), Some(herdr_wt.clone()))
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let mut off = 0u64;
    loop {
        let c = src
            .export_read(&json!({ "job": job, "offset": off }))
            .unwrap();
        let d = c["data"].as_str().unwrap();
        dst.import_write(&json!({ "job": imp, "offset": off, "data": d }))
            .unwrap();
        off += base64::engine::general_purpose::STANDARD
            .decode(d)
            .unwrap()
            .len() as u64;
        if c["eof"] == json!(true) {
            break;
        }
    }
    dst.import_commit(&json!({ "job": imp, "size": size }))
        .unwrap();
    let done = wait(&dst, &imp);
    assert_eq!(done["state"], json!("done"), "{done}");
    assert_eq!(done["joined"], json!(true));
    let wt = PathBuf::from(done["worktrees"][0]["path"].as_str().unwrap());
    assert!(wt.starts_with(herdr_wt.join("atlas")), "{}", wt.display());
    assert_eq!(
        std::fs::read_to_string(wt.join("f.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "feat\n"
    );
    assert!(wt.join("wip.txt").is_file(), "uncommitted work came along");
    assert!(
        target.join("local.txt").is_file(),
        "the checkout there is untouched"
    );
    let listed = git(&target, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains("branch refs/heads/feat/y"), "{listed}");
    assert!(git(&target, &["for-each-ref", "refs/deck-transfer"]).is_empty());
    let new_cwd = done["sessions"][0]["cwd"].as_str().unwrap();
    assert!(dst_root
        .join(".claude")
        .join("projects")
        .join(project_dir_name(new_cwd))
        .join(format!("{SID}.jsonl"))
        .is_file());

    // Another repository under that name is refused.
    let other = dst_root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    std::fs::write(other.join("x"), "x").unwrap();
    commit(&other, "x");
    let again = relay(&src, &export, &dst, "repo", Some(other.clone()), "skip");
    assert_eq!(again["state"], json!("failed"));
    assert!(
        again["message"]
            .as_str()
            .unwrap()
            .contains("another repository"),
        "{again}"
    );
    let _ = std::fs::remove_dir_all(&src_root);
    let _ = std::fs::remove_dir_all(&dst_root);
}

#[test]
fn only_worktrees_on_a_branch_on_disk_and_outside_temp_travel() {
    let wt = |path: &str, branch: Option<&str>| Worktree {
        path: path.into(),
        branch: branch.map(str::to_string),
        head: None,
        bare: false,
    };
    let list = vec![
        wt("/r", Some("main")),
        wt("/wt/feat", Some("feat")),
        wt("/wt/detached", None),
        wt("/gone", Some("old")),
        wt(
            r"C:\Users\me\AppData\Local\Temp\claude\x\bundle2073",
            Some("tmp"),
        ),
    ];
    let (keep, skipped) = transferable(
        list,
        "/r",
        Path::new("C:/Users/me/AppData/Local/Temp"),
        |p| p != "/gone",
    );
    assert_eq!(
        keep.iter().map(|w| w.path.as_str()).collect::<Vec<_>>(),
        vec!["/r", "/wt/feat"]
    );
    assert_eq!(skipped.len(), 3);
}

#[test]
fn a_moved_session_says_where_its_past_ends() {
    let root = temp("last-row");
    let main = root.join("s.jsonl");
    let side = root.join("s");
    std::fs::create_dir_all(side.join("subagents")).unwrap();
    std::fs::write(
        &main,
        concat!(
            r#"{"type":"user","uuid":"a","timestamp":"2026-01-01T10:00:00.000Z"}"#,
            "\n",
            r#"{"type":"assistant","uuid":"b","timestamp":"2026-01-01T10:00:05.000Z"}"#,
            "\n",
            r#"{"type":"last-prompt"}"#,
            "\n",
        ),
    )
    .unwrap();
    std::fs::write(
        side.join("subagents/agent-x.jsonl"),
        r#"{"type":"assistant","uuid":"c","timestamp":"2026-01-01T10:00:09.000Z"}"#,
    )
    .unwrap();
    let (last, at) = last_row(&main, &side);
    assert_eq!(last.as_deref(), Some("b"));
    assert_eq!(at, "2026-01-01T10:00:09.000Z");
}

/// A repository `atlas` with one commit and the linked worktree `wt-feat`, and
/// a conversation in it.
struct Source {
    root: PathBuf,
    t: Transfer,
    repo: PathBuf,
    feat: PathBuf,
    transcript: PathBuf,
}

impl Source {
    fn new(name: &str) -> Self {
        let root = temp(name);
        let repo = root.join("atlas");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        commit(&repo, "first");
        let feat = root.join("wt-feat");
        worktree(&repo, &["-b", "feat/x"], &feat);
        let projects = root.join(".claude/projects");
        let dir = projects.join(project_dir_name(&feat.to_string_lossy()));
        std::fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join(format!("{SID}.jsonl"));
        std::fs::write(&transcript, "{\"type\":\"user\",\"uuid\":\"a\"}\n").unwrap();
        Source {
            t: Transfer::new(places(&root)),
            root,
            repo,
            feat,
            transcript,
        }
    }

    fn params(&self, whole: bool) -> Value {
        json!({
            "kind": "repo", "repo": self.repo, "whole": whole, "move": true,
            "worktrees": [{ "path": self.feat, "branch": "feat/x" }],
            "sessions": [{ "session_id": SID, "cwd": self.feat }],
        })
    }

    fn pack(&self, whole: bool) -> Value {
        let job = self.t.export_start(&self.params(whole)).unwrap();
        wait(&self.t, job["job"].as_str().unwrap())
    }

    fn remove(&self, whole: bool, expect: &Value) -> Value {
        let mut params = self.params(whole);
        params["expect"] = expect.clone();
        let job = self.t.remove_start(&params).unwrap();
        wait(&self.t, job["job"].as_str().unwrap())
    }

    fn is_whole(&self) -> bool {
        self.repo.join("a.txt").is_file() && self.feat.is_dir() && self.transcript.is_file()
    }
}

/// Every file with its content: the checkouts, the branches in `.git` and the
/// conversations. (Not the packs, and not git's index: looking refreshes it.)
fn files(root: &Path) -> Vec<(String, Vec<u8>)> {
    pack::files_under(root)
        .unwrap()
        .into_iter()
        .filter(|(rel, _)| !rel.starts_with("work/") && !rel.ends_with("/index"))
        .map(|(rel, path)| (rel, std::fs::read(path).unwrap()))
        .collect()
}

fn worktree(repo: &Path, args: &[&str], at: &Path) {
    let at = at.to_string_lossy();
    git(
        repo,
        &[&["worktree", "add", "-q"], args, &[at.as_ref()]].concat(),
    );
}

fn append(path: &Path, text: &str) {
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn said_first(end: &Value, start: &str) -> bool {
    end["message"].as_str().unwrap().starts_with(start)
}

/// What no pack carries stops a move before anything is packed (#172).
#[test]
fn a_move_that_would_lose_something_is_refused_before_packing() {
    type Make = fn(&Source);
    let cases: &[(&str, bool, &str, Make)] = &[
        ("edited", true, "uncommitted changes in", |s| {
            worktree(&s.repo, &["--detach"], &s.root.join("wt-loose"));
            std::fs::write(s.root.join("wt-loose/a.txt"), "two\n").unwrap();
        }),
        ("newfile", true, "uncommitted changes in", |s| {
            worktree(&s.repo, &["--detach"], &s.root.join("wt-loose"));
            std::fs::write(s.root.join("wt-loose/b.txt"), "two\n").unwrap();
        }),
        ("loose", true, "commits on no branch in", |s| {
            worktree(&s.repo, &["--detach"], &s.root.join("wt-loose"));
            std::fs::write(s.root.join("wt-loose/a.txt"), "two\n").unwrap();
            commit(&s.root.join("wt-loose"), "loose");
        }),
        ("stash", true, "stashed changes", |s| {
            std::fs::write(s.repo.join("a.txt"), "two\n").unwrap();
            let me = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
            git(&s.repo, &[&me[..], &["stash", "-q"]].concat());
        }),
        ("nested", false, "the repository", |s| {
            std::fs::create_dir_all(s.feat.join("vendor/lib")).unwrap();
            git(&s.feat.join("vendor/lib"), &["init", "-q", "-b", "main"]);
            std::fs::write(s.feat.join("vendor/lib/x"), "x").unwrap();
            commit(&s.feat.join("vendor/lib"), "inside");
        }),
        ("inner", false, "the worktree", |s| {
            worktree(&s.repo, &["-b", "inner"], &s.feat.join("inner"));
        }),
        #[cfg(unix)]
        ("link", false, "the link", |s| {
            std::os::unix::fs::symlink(&s.repo, s.feat.join("shared")).unwrap();
        }),
        ("skipped", false, "a.txt that git does not see", |s| {
            git(&s.feat, &["update-index", "--skip-worktree", "a.txt"]);
            std::fs::write(s.feat.join("a.txt"), "two\n").unwrap();
        }),
        ("assumed", true, "uncommitted changes in", |s| {
            let loose = s.root.join("wt-loose");
            worktree(&s.repo, &["--detach"], &loose);
            git(&loose, &["update-index", "--assume-unchanged", "a.txt"]);
            std::fs::write(loose.join("a.txt"), "two\n").unwrap();
        }),
        ("staged-edit", false, "the staged version of", |s| {
            std::fs::write(s.feat.join("a.txt"), "two\n").unwrap();
            git(&s.feat, &["add", "a.txt"]);
            std::fs::write(s.feat.join("a.txt"), "three\n").unwrap();
        }),
        ("staged-gone", true, "the staged version of", |s| {
            std::fs::write(s.repo.join("b.txt"), "two\n").unwrap();
            git(&s.repo, &["add", "b.txt"]);
            std::fs::remove_file(s.repo.join("b.txt")).unwrap();
        }),
        ("lfs", false, "Git LFS", |s| {
            std::fs::write(s.feat.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
            std::fs::write(s.feat.join("big.bin"), "big").unwrap();
            commit(&s.feat, "big");
        }),
        ("lfs-elsewhere", true, "Git LFS", |s| {
            std::fs::create_dir_all(s.repo.join(".git/lfs/objects/ab")).unwrap();
        }),
        ("submodule", true, "the submodule", |s| {
            let lib = s.root.join("lib");
            std::fs::create_dir_all(&lib).unwrap();
            git(&lib, &["init", "-q", "-b", "main"]);
            std::fs::write(lib.join("x"), "x").unwrap();
            commit(&lib, "lib");
            let add = ["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
            git(
                &s.repo,
                &[&add[..], &[&lib.to_string_lossy(), "lib"]].concat(),
            );
            commit(&s.repo, "with lib");
            assert_eq!(s.pack(true)["state"], json!("done"), "a clean one travels");
            std::fs::write(s.repo.join("lib/x"), "mine").unwrap();
        }),
    ];
    for (name, whole, said, make) in cases {
        let s = Source::new(name);
        make(&s);
        let before = files(&s.root);
        let end = s.pack(*whole);
        assert_eq!(end["state"], json!("failed"), "{name}: {end}");
        assert!(
            end["message"].as_str().unwrap().contains(said),
            "{name}: {end}"
        );
        assert!(said_first(
            &end,
            "a move would delete what does not travel: "
        ));
        assert!(files(&s.root) == before, "{name}");
        // A Deck that knows nothing of it is not let through either.
        let end = s.remove(*whole, &Value::Null);
        assert_eq!(end["state"], json!("failed"), "{name}: {end}");
        assert!(said_first(
            &end,
            "nothing was removed, this did not travel: "
        ));
        assert!(files(&s.root) == before, "{name}");
        // A copy takes nothing away and goes as ever.
        let mut copy = s.params(*whole);
        copy["move"] = json!(false);
        let job = s.t.export_start(&copy).unwrap();
        let end = wait(&s.t, job["job"].as_str().unwrap());
        assert_eq!(end["state"], json!("done"), "{name}: {end}");
        let _ = std::fs::remove_dir_all(&s.root);
    }
}

#[test]
fn a_move_out_of_a_place_that_may_not_be_emptied_is_refused_before_packing() {
    let mut s = Source::new("place");
    s.t.places.removable = Some(s.root.join("elsewhere"));
    std::fs::create_dir_all(s.root.join("elsewhere")).unwrap();
    let end = s.pack(true);
    assert_eq!(end["state"], json!("failed"), "{end}");
    let end = s.remove(true, &Value::Null);
    assert!(end["message"].as_str().unwrap().contains("not inside"));
    assert!(s.is_whole(), "the conversation is still there too");
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Work done between the packing and the removal is not deleted (#172).
#[test]
fn what_changed_after_packing_stops_the_removal() {
    type Change = fn(&Source);
    let cases: &[(&str, bool, &str, Change)] = &[
        ("commit", false, "feat/x", |s| {
            std::fs::write(s.feat.join("a.txt"), "two\n").unwrap();
            commit(&s.feat, "later");
        }),
        ("edit", false, "the uncommitted changes in", |s| {
            std::fs::write(s.feat.join("a.txt"), "two\n").unwrap();
        }),
        ("file", false, "later.txt", |s| {
            std::fs::write(s.feat.join("later.txt"), "x").unwrap();
        }),
        ("branch", true, "other", |s| {
            git(&s.repo, &["branch", "other"]);
        }),
        ("tree", true, "wt-later", |s| {
            worktree(&s.repo, &["--detach"], &s.root.join("wt-later"));
        }),
        ("session", false, SID, |s| {
            append(&s.transcript, "{\"type\":\"user\",\"uuid\":\"b\"}\n");
        }),
        ("subagent", true, SID, |s| {
            let side = s.transcript.with_extension("").join("subagents");
            std::fs::create_dir_all(&side).unwrap();
            std::fs::write(side.join("agent-x.jsonl"), "{\"uuid\":\"c\"}\n").unwrap();
        }),
        ("session-gone", false, SID, |s| {
            std::fs::remove_file(&s.transcript).unwrap();
        }),
        // These no pack would carry at all.
        ("staged-later", false, "the staged version of", |s| {
            std::fs::write(s.feat.join("a.txt"), "two\n").unwrap();
            git(&s.feat, &["add", "a.txt"]);
            std::fs::write(s.feat.join("a.txt"), "three\n").unwrap();
        }),
        ("lfs-later", false, "Git LFS", |s| {
            std::fs::write(s.feat.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
            std::fs::write(s.feat.join("big.bin"), "big").unwrap();
            commit(&s.feat, "big");
        }),
        ("nested-later", false, "the repository", |s| {
            std::fs::create_dir_all(s.feat.join("lib")).unwrap();
            git(&s.feat.join("lib"), &["init", "-q", "-b", "main"]);
            std::fs::write(s.feat.join("lib/x"), "x").unwrap();
            commit(&s.feat.join("lib"), "inside");
        }),
    ];
    for (name, whole, said, change) in cases {
        let s = Source::new(name);
        let packed = s.pack(*whole);
        assert_eq!(packed["state"], json!("done"), "{name}: {packed}");
        change(&s);
        let before = files(&s.root);
        let end = s.remove(*whole, &packed["fingerprint"]);
        assert_eq!(end["state"], json!("failed"), "{name}: {end}");
        assert!(
            end["message"].as_str().unwrap().contains(said),
            "{name}: {end}"
        );
        let start = if name.ends_with("-later") {
            "nothing was removed, this did not travel: "
        } else {
            "nothing was removed, this changed after it was packed: "
        };
        assert!(said_first(&end, start), "{name}: {end}");
        assert!(files(&s.root) == before, "{name}");
        let _ = std::fs::remove_dir_all(&s.root);
    }
}

/// A move asked for again after its source has gone.
#[test]
fn a_removal_without_its_repository_takes_the_conversations_alone() {
    // An older Deck compares nothing: what is left goes, and again is no error.
    let s = Source::new("gone");
    std::fs::remove_dir_all(&s.repo).unwrap();
    for _ in 0..2 {
        let end = s.remove(true, &Value::Null);
        assert_eq!(end["state"], json!("done"), "{end}");
        assert!(!s.transcript.exists());
        assert!(s.feat.is_dir(), "without its repository nobody names it");
    }
    let _ = std::fs::remove_dir_all(&s.root);

    let s = Source::new("gone-as-packed");
    let packed = s.pack(true);
    std::fs::remove_dir_all(&s.repo).unwrap();
    append(&s.transcript, &row("b"));
    let end = s.remove(true, &packed["fingerprint"]);
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert!(s.transcript.is_file(), "it went on");
    std::fs::write(&s.transcript, row("a")).unwrap();
    let end = s.remove(true, &packed["fingerprint"]);
    assert_eq!(end["state"], json!("done"), "{end}");
    assert!(!s.transcript.exists());
    // Now the conversation has gone too, which is not as it was packed.
    let end = s.remove(true, &packed["fingerprint"]);
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert!(end["message"].as_str().unwrap().contains(SID), "{end}");
    let _ = std::fs::remove_dir_all(&s.root);
}

/// git removes no locked worktree. What went before it is gone, the rest and
/// the conversations stay.
#[test]
fn a_removal_that_stops_halfway_keeps_the_conversations() {
    let s = Source::new("halfway");
    let locked = s.root.join("wt-locked");
    worktree(&s.repo, &["-b", "held"], &locked);
    git(&s.repo, &["worktree", "lock", &locked.to_string_lossy()]);
    let mut params = s.params(false);
    params["worktrees"] = json!([{ "path": s.feat }, { "path": locked }]);
    let run = |start: crate::Result<Value>| wait(&s.t, start.unwrap()["job"].as_str().unwrap());
    let packed = run(s.t.export_start(&params));
    assert_eq!(packed["state"], json!("done"), "{packed}");
    params["expect"] = packed["fingerprint"].clone();
    let end = run(s.t.remove_start(&params));
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert!(!s.feat.exists());
    assert!(git(&s.repo, &["branch", "--list", "feat/x"]).is_empty());
    assert!(locked.join("a.txt").is_file() && s.transcript.is_file());
    assert!(!git(&s.repo, &["branch", "--list", "held"]).is_empty());

    // The same again is refused: it is not what was packed any more.
    git(&s.repo, &["worktree", "unlock", &locked.to_string_lossy()]);
    let end = run(s.t.remove_start(&params));
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert!(end["message"].as_str().unwrap().contains("feat/x"), "{end}");
    assert!(locked.is_dir() && s.transcript.is_file());
    params["expect"] = Value::Null;
    let end = run(s.t.remove_start(&params));
    assert_eq!(end["state"], json!("done"), "{end}");
    assert!(!locked.exists() && !s.transcript.exists());
    assert!(s.repo.join("a.txt").is_file());
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The files that were compared are the ones that go. One that turns up after
/// the checks was compared with nothing.
#[test]
fn a_conversation_that_turns_up_after_the_checks_stays() {
    let s = Source::new("late");
    let packed = s.pack(false);
    let mut params = s.params(false);
    params["expect"] = packed["fingerprint"].clone();
    let cleared = removal::Cleared::check(s.t.places(), &params).unwrap();
    let elsewhere = s.root.join(".claude/projects/elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let late = elsewhere.join(format!("{SID}.jsonl"));
    std::fs::rename(&s.transcript, &late).unwrap();
    let (_, job) = s.t.jobs.start("Removing").unwrap();
    cleared.remove(&job).unwrap();
    assert!(!s.feat.exists() && late.is_file());
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A folder that is there but is no repository (any more) cannot be judged.
#[test]
fn a_folder_that_is_no_repository_is_not_removed() {
    let s = Source::new("no-git");
    let packed = s.pack(true);
    std::fs::remove_dir_all(s.repo.join(".git")).unwrap();
    for expect in [&packed["fingerprint"], &Value::Null] {
        let end = s.remove(true, expect);
        assert_eq!(end["state"], json!("failed"), "{end}");
        let said = end["message"].as_str().unwrap();
        assert!(said.contains("is not a git repository"), "{end}");
        assert!(s.is_whole());
    }
    let _ = std::fs::remove_dir_all(&s.root);
}

#[test]
fn an_unchanged_repository_goes_with_its_clean_loose_and_inner_worktrees() {
    let s = Source::new("same");
    let loose = s.root.join("wt-loose");
    worktree(&s.repo, &["--detach"], &loose);
    std::fs::write(loose.join("run.log"), "ignored").unwrap();
    worktree(&s.repo, &["-b", "inner"], &s.repo.join("trees/inner"));
    std::fs::write(s.repo.join("a.txt"), "two\n").unwrap();
    std::fs::write(s.feat.join("new.txt"), "new\n").unwrap();
    let packed = s.pack(true);
    assert_eq!(packed["state"], json!("done"), "{packed}");
    // What Claude notes when it closes is no new turn, and a fetch is no work.
    append(&s.transcript, "{\"type\":\"last-prompt\"}\n");
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "main"]);
    let end = s.remove(true, &packed["fingerprint"]);
    assert_eq!(end["state"], json!("done"), "{end}");
    assert!(!s.repo.exists() && !s.feat.exists() && !loose.exists());
    assert!(!s.transcript.exists());
    let _ = std::fs::remove_dir_all(&s.root);
}

/// What git is told not to look at is no obstacle while it is as committed,
/// nor are files that a sparse checkout leaves out, nor what is only staged.
#[test]
fn a_move_takes_flagged_files_without_an_edit() {
    let s = Source::new("flagged");
    for name in ["b.txt", "c.txt"] {
        std::fs::write(s.feat.join(name), "one\n").unwrap();
    }
    commit(&s.feat, "more");
    git(&s.feat, &["update-index", "--assume-unchanged", "a.txt"]);
    git(
        &s.feat,
        &["update-index", "--skip-worktree", "b.txt", "c.txt"],
    );
    std::fs::remove_file(s.feat.join("c.txt")).unwrap();
    std::fs::write(s.feat.join("d.txt"), "new\n").unwrap();
    git(&s.feat, &["add", "d.txt"]);
    let packed = s.pack(true);
    assert_eq!(packed["state"], json!("done"), "{packed}");
    let end = s.remove(true, &packed["fingerprint"]);
    assert_eq!(end["state"], json!("done"), "{end}");
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Git says `proj` of a bare `proj/.git`, and nothing of the files in it.
#[test]
fn files_beside_a_bare_repository_stop_a_move() {
    let from = Source::new("bare-beside");
    // The repository in the folder's `.git`, and the folder itself as the repository.
    beside_a_bare_repository(&from, "proj", ".git");
    beside_a_bare_repository(&from, "depot", "");
    let _ = std::fs::remove_dir_all(&from.root);
}

fn beside_a_bare_repository(from: &Source, name: &str, git_dir: &str) {
    let proj = from.root.join(name);
    let clone = ["clone", "-q", "--bare", "."];
    let git_dir = proj.join(git_dir);
    git(
        &from.repo,
        &[&clone[..], &[&git_dir.to_string_lossy()]].concat(),
    );
    let main = proj.join("trees").join("main");
    git(
        &git_dir,
        &["worktree", "add", "-q", &main.to_string_lossy(), "main"],
    );
    // `git worktree remove` leaves the folder above.
    std::fs::create_dir_all(proj.join("feature")).unwrap();
    let params = json!({ "kind": "repo", "repo": main, "whole": true, "move": true });
    let end = |from: &Source| {
        let job = from.t.export_start(&params).unwrap();
        wait(&from.t, job["job"].as_str().unwrap())
    };
    let packed = end(from);
    assert_eq!(packed["state"], json!("done"), "{packed}");
    for loose in [proj.join("notes.txt"), proj.join("trees").join("notes.txt")] {
        std::fs::write(&loose, "only here").unwrap();
        let mut removal = params.clone();
        removal["expect"] = packed["fingerprint"].clone();
        let job = from.t.remove_start(&removal);
        let gone = job.map(|j| wait(&from.t, j["job"].as_str().unwrap())["state"].clone());
        assert_ne!(gone.ok(), Some(json!("done")));
        assert!(loose.is_file() && main.is_dir());
        let again = end(from);
        assert_eq!(again["state"], json!("failed"), "{again}");
        assert!(
            again.to_string().contains("beside the bare repository"),
            "{again}"
        );
        std::fs::remove_file(&loose).unwrap();
    }
}

/// The main entry of a bare repository has no files and no branch of its own.
#[test]
fn a_bare_repository_with_worktrees_moves_whole() {
    let (from, to) = (Source::new("bare"), temp("bare-to"));
    let dst = Transfer::new(places(&to));
    let bare = from.root.join("depot.git");
    let clone = ["clone", "-q", "--bare", "."];
    git(
        &from.repo,
        &[&clone[..], &[&bare.to_string_lossy()]].concat(),
    );
    let (main, next) = (from.root.join("wt-main"), from.root.join("wt-next"));
    git(
        &bare,
        &["worktree", "add", "-q", &main.to_string_lossy(), "main"],
    );
    worktree(&bare, &["-b", "next"], &next);
    std::fs::write(next.join("new.txt"), "new\n").unwrap();
    let mut params = json!({ "kind": "repo", "repo": main, "whole": true, "move": true });
    let job = from.t.export_start(&params).unwrap();
    let packed = wait(&from.t, job["job"].as_str().unwrap());
    assert_eq!(packed["state"], json!("done"), "{packed}");
    let done = relay(
        &from.t,
        &params,
        &dst,
        "repo",
        Some(to.join("depot")),
        "skip",
    );
    assert_eq!(done["state"], json!("done"), "{done}");
    let there = PathBuf::from(done["worktrees"][1]["path"].as_str().unwrap());
    assert!(there.join("new.txt").is_file());
    params["expect"] = packed["fingerprint"].clone();
    let job = from.t.remove_start(&params).unwrap();
    let end = wait(&from.t, job["job"].as_str().unwrap());
    assert_eq!(end["state"], json!("done"), "{end}");
    assert!(!bare.exists() && !main.exists() && !next.exists());
    let _ = std::fs::remove_dir_all(&from.root);
    let _ = std::fs::remove_dir_all(&to);
}

/// One machine under two addresses: what "arrives" there is the source itself.
#[test]
fn a_move_to_its_own_machine_is_refused_there() {
    let s = Source::new("self");
    let skill = s.root.join(".claude/skills/drain");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "Drain it.").unwrap();
    let harness = json!({ "kind": "harness", "items": ["skills/drain"], "move": true });
    // The other address may come with another folder for Deck's own files.
    let mut there = places(&s.root);
    there.work = s.root.join("work-too");
    for t in [Transfer::new(places(&s.root)), Transfer::new(there)] {
        for (params, target) in [
            (s.params(false), Some(s.repo.clone())),
            (s.params(true), Some(s.root.join("other-name"))),
            (harness.clone(), None),
        ] {
            let kind = params["kind"].as_str().unwrap();
            let end = relay(&s.t, &params, &t, kind, target, "overwrite");
            assert_eq!(end["state"], json!("failed"), "{end}");
            let said = end["message"].as_str().unwrap();
            assert!(said.contains("the same machine"), "{end}");
        }
    }
    assert!(s.is_whole() && skill.join("SKILL.md").is_file());
    assert!(!s.root.join("other-name").exists());
    // A copy goes as ever.
    let mut copy = s.params(false);
    copy["move"] = json!(false);
    let to = Some(s.repo.clone());
    let end = relay(&s.t, &copy, &s.t, "repo", to, "skip");
    assert_eq!(end["state"], json!("done"), "{end}");
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Without a first commit the staged files are nowhere else.
#[test]
fn staged_files_of_a_repository_without_commits_travel() {
    let (from, to) = (temp("staged"), temp("staged-to"));
    let (src, dst) = (Transfer::new(places(&from)), Transfer::new(places(&to)));
    let repo = from.join("fresh");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("draft.md"), "draft").unwrap();
    git(&repo, &["add", "draft.md"]);
    let export = json!({ "kind": "repo", "repo": repo, "whole": true, "move": true });
    let done = relay(&src, &export, &dst, "repo", Some(to.join("fresh")), "skip");
    assert_eq!(done["state"], json!("done"), "{done}");
    assert!(to.join("fresh/draft.md").is_file());
    let _ = std::fs::remove_dir_all(&from);
    let _ = std::fs::remove_dir_all(&to);
}

/// The source of a copy that is made twice, and the machine it goes to.
struct Twice {
    s: Source,
    root: PathBuf,
    t: Transfer,
}

impl Twice {
    fn new(name: &str) -> Self {
        let root = temp(&format!("{name}-to"));
        Twice {
            s: Source::new(name),
            t: Transfer::new(places(&root)),
            root,
        }
    }

    /// The whole repository with its conversation, as a copy.
    fn copy(&self) -> Value {
        let mut params = self.s.params(true);
        params["move"] = json!(false);
        let to = Some(self.root.join("atlas"));
        relay(&self.s.t, &params, &self.t, "repo", to, "skip")
    }

    /// The user deletes the folders by hand; the conversation stays.
    fn delete_folders(&self) {
        std::fs::remove_dir_all(self.root.join("atlas")).unwrap();
        std::fs::remove_dir_all(self.root.join("worktrees")).unwrap();
    }

    fn transcript(&self) -> PathBuf {
        let projects = self.root.join(".claude/projects");
        let file = format!("{SID}.jsonl");
        pack::files_under(&projects)
            .unwrap()
            .into_iter()
            .find(|(rel, _)| rel.ends_with(&file))
            .unwrap()
            .1
    }
}

impl Drop for Twice {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.s.root);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn row(uuid: &str) -> String {
    format!("{}\n", json!({ "type": "user", "uuid": uuid }))
}

fn uuids(transcript: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(transcript).unwrap();
    text.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["uuid"].to_string())
        .collect()
}

/// A second copy never cuts what was said on the target since the first (#182).
#[test]
fn a_second_copy_keeps_the_longer_conversation() {
    let c = Twice::new("longer");
    let sub = |t: &Path| t.with_extension("").join("subagents/agent-x.jsonl");
    std::fs::create_dir_all(sub(&c.s.transcript).parent().unwrap()).unwrap();
    std::fs::write(sub(&c.s.transcript), row("s1")).unwrap();
    assert_eq!(c.copy()["state"], json!("done"));
    let there = c.transcript();
    append(&there, &row("b"));
    append(&sub(&there), &row("s2"));

    c.delete_folders();
    let again = c.copy();
    assert_eq!(again["state"], json!("done"), "{again}");
    assert_eq!(uuids(&there), ["\"a\"", "\"b\""]);
    assert_eq!(uuids(&sub(&there)), ["\"s1\"", "\"s2\""]);
    assert_eq!(again["sessions"][0]["id"], json!(SID));

    // The source went on from there: now its conversation is the longer one.
    append(&c.s.transcript, &row("b"));
    append(&c.s.transcript, &row("c"));
    append(&sub(&c.s.transcript), &row("s2"));
    append(&sub(&c.s.transcript), &row("s3"));
    c.delete_folders();
    assert_eq!(c.copy()["state"], json!("done"));
    assert_eq!(uuids(&there).len(), 3);
    assert_eq!(uuids(&sub(&there)).len(), 3);
}

/// Claude's own notes have no `uuid` and are written on each side when it
/// closes: they are no turn and keep no conversation apart (#182).
#[test]
fn notes_without_a_uuid_do_not_part_two_conversations() {
    const NOTE: &str = "{\"type\":\"last-prompt\"}\n";
    let c = Twice::new("notes");
    assert_eq!(c.copy()["state"], json!("done"));
    let there = c.transcript();
    append(&there, NOTE);
    append(&c.s.transcript, &row("b"));
    c.delete_folders();
    let end = c.copy();
    assert_eq!(end["state"], json!("done"), "{end}");
    assert_eq!(uuids(&there), ["\"a\"", "\"b\""]);

    append(&c.s.transcript, NOTE);
    append(&there, &row("c"));
    c.delete_folders();
    let end = c.copy();
    assert_eq!(end["state"], json!("done"), "{end}");
    assert_eq!(uuids(&there), ["\"a\"", "\"b\"", "\"c\""]);
}

#[test]
fn which_of_two_transcripts_goes_on() {
    let (a, b) = (row("a"), row("b"));
    let (note, other) = ("{\"type\":\"x\"}\n", "{\"type\":\"y\"}\n");
    // A file without any `uuid` (a journal of subagents) is compared whole.
    assert_eq!(holds(note, &format!("{note}{other}")), Some(false));
    assert_eq!(holds(&format!("{note}{other}"), note), Some(true));
    assert_eq!(holds(note, other), None);
    // The same turns: notes that only follow come along, others stay.
    assert_eq!(holds(&a, &format!("{a}{note}")), Some(false));
    assert_eq!(
        holds(&format!("{a}{note}"), &format!("{a}{other}")),
        Some(true)
    );
    assert_eq!(
        holds(&format!("{note}{a}"), &format!("{a}{b}")),
        Some(false)
    );
    assert_eq!(
        holds(&format!("{a}{b}"), &format!("{a}{note}{note}")),
        Some(true)
    );
    assert_eq!(holds(&format!("{a}{note}"), &b), None);
}

#[test]
fn a_conversation_that_went_two_ways_is_refused_by_name() {
    let c = Twice::new("apart");
    assert_eq!(c.copy()["state"], json!("done"));
    let there = c.transcript();
    append(&there, &row("mine"));
    append(&c.s.transcript, &row("yours"));
    c.delete_folders();
    // An empty folder is as free as none and is left as it was.
    std::fs::create_dir_all(c.root.join("atlas")).unwrap();
    let end = c.copy();
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert!(end["message"].as_str().unwrap().contains(SID), "{end}");
    assert_eq!(uuids(&there), ["\"a\"", "\"mine\""]);
    let left = std::fs::read_dir(c.root.join("atlas")).unwrap().count();
    assert_eq!(left, 0, "no half of a repository is left");
    assert!(pack::files_under(&c.root.join("worktrees"))
        .unwrap()
        .is_empty());
}

/// One conversation that went another way stops them all: also one that would
/// only have grown is as it was.
#[test]
fn a_conflict_leaves_every_conversation_as_it_was() {
    const OTHER: &str = "ffffffff-1234-4abc-9def-001122334455";
    let c = Twice::new("apart-of-two");
    let second = |t: &Path| t.with_file_name(format!("{OTHER}.jsonl"));
    std::fs::write(second(&c.s.transcript), row("x")).unwrap();
    let copy = || {
        let mut params = c.s.params(true);
        params["move"] = json!(false);
        params["sessions"] = json!([
            { "session_id": SID, "cwd": c.s.feat }, { "session_id": OTHER, "cwd": c.s.feat },
        ]);
        let to = Some(c.root.join("atlas"));
        relay(&c.s.t, &params, &c.t, "repo", to, "skip")
    };
    assert_eq!(copy()["state"], json!("done"));
    append(&c.s.transcript, &row("b"));
    append(&second(&c.s.transcript), &row("yours"));
    append(&second(&c.transcript()), &row("mine"));
    c.delete_folders();
    let before = files(&c.root);
    let end = copy();
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert!(end["message"].as_str().unwrap().contains(OTHER), "{end}");
    assert!(files(&c.root) == before);
}

/// What lies beside a conversation goes with it: replaced when the one that came
/// is longer, else only what is missing is put there.
#[test]
fn files_beside_a_conversation_follow_the_longer_one() {
    let c = Twice::new("beside");
    let (note, more) = ("tool-results/note.txt", "tool-results/more.txt");
    let side = |t: &Path, name: &str| t.with_extension("").join(name);
    std::fs::create_dir_all(side(&c.s.transcript, note).parent().unwrap()).unwrap();
    std::fs::write(side(&c.s.transcript, note), "from there").unwrap();
    assert_eq!(c.copy()["state"], json!("done"));
    let there = c.transcript();
    let read = |name: &str| std::fs::read_to_string(side(&there, name)).unwrap();

    std::fs::write(side(&there, note), "from here").unwrap();
    std::fs::write(side(&c.s.transcript, more), "more").unwrap();
    c.delete_folders();
    assert_eq!(c.copy()["state"], json!("done"));
    assert_eq!([read(note), read(more)], ["from here", "more"]);

    append(&c.s.transcript, &row("b"));
    c.delete_folders();
    assert_eq!(c.copy()["state"], json!("done"));
    assert_eq!(read(note), "from there");
}

/// The next copy completes what one that broke off while it wrote has left.
#[test]
fn a_copy_that_broke_off_among_the_sessions_can_be_repeated() {
    let c = Twice::new("broken-off");
    let side = |t: &Path| t.with_extension("").join("note.txt");
    std::fs::create_dir_all(c.s.transcript.with_extension("")).unwrap();
    std::fs::write(side(&c.s.transcript), "note").unwrap();
    assert_eq!(c.copy()["state"], json!("done"));
    let there = c.transcript();
    append(&c.s.transcript, &row("b"));
    std::fs::remove_file(side(&there)).unwrap();
    std::fs::create_dir(side(&there)).unwrap();
    c.delete_folders();
    let end = c.copy();
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert_eq!(uuids(&there), ["\"a\"", "\"b\""], "it was the first to go");
    assert!(!c.root.join("atlas").exists(), "the new folders went again");

    std::fs::remove_dir(side(&there)).unwrap();
    append(&there, &row("mine"));
    let end = c.copy();
    assert_eq!(end["state"], json!("done"), "{end}");
    assert_eq!(uuids(&there), ["\"a\"", "\"b\"", "\"mine\""]);
    assert_eq!(std::fs::read_to_string(side(&there)).unwrap(), "note");
    let parts = files(&c.root);
    assert!(!parts.iter().any(|(rel, _)| rel.ends_with(".part")));
}

/// A join that failed leaves no record that the next one takes for a checkout.
#[test]
fn a_join_can_be_repeated_after_it_failed() {
    let c = Twice::new("rejoin");
    assert_eq!(c.copy()["state"], json!("done"));
    let there = c.root.join("atlas");
    let next = c.s.root.join("wt-next");
    worktree(&c.s.repo, &["-b", "next"], &next);
    std::fs::write(next.join("new.txt"), "new\n").unwrap();
    let transcript = c.transcript();
    append(&transcript, &row("mine"));
    append(&c.s.transcript, &row("yours"));
    let join = |session: bool| {
        let mut params = json!({
            "kind": "repo", "repo": c.s.repo, "whole": false,
            "worktrees": [{ "path": c.s.feat }, { "path": next }],
        });
        if session {
            params["sessions"] = c.s.params(false)["sessions"].clone();
        }
        relay(&c.s.t, &params, &c.t, "repo", Some(there.clone()), "skip")
    };
    let checkouts = || git(&there, &["worktree", "list", "--porcelain"]);
    let before = checkouts();
    std::fs::write(c.s.feat.join("wip.txt"), "wip\n").unwrap();
    let end = join(true);
    assert_eq!(end["state"], json!("failed"), "{end}");
    assert_eq!(checkouts(), before, "no record of the worktree is left");
    let feat = c.root.join("worktrees/atlas/feat-x");
    assert!(
        !feat.join("wip.txt").exists(),
        "the checkout there is as it was"
    );

    // An older server left the record of a folder that is gone.
    let gone = c.root.join("worktrees/atlas/next");
    git(
        &there,
        &["worktree", "add", "-q", &gone.to_string_lossy(), "next"],
    );
    std::fs::remove_dir_all(&gone).unwrap();
    let end = join(false);
    assert_eq!(end["state"], json!("done"), "{end}");
    let path = PathBuf::from(end["worktrees"][1]["path"].as_str().unwrap());
    assert_eq!(git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]), "next");
    assert!(path.join("new.txt").is_file());
}
