use super::*;
use crate::store::Files;

fn dir() -> &'static str {
    if cfg!(windows) {
        r"C:\srv\app"
    } else {
        "/srv/app"
    }
}

fn spec(harness: Value) -> Result<Spec, String> {
    let mut v = json!({
        "contract": 2, "name": "Atlas", "trigger": { "kind": "interval", "every_s": 60 },
        "work": { "agent": { "prompt": "Look", "workspace": dir(), "harness": harness } },
    });
    if v["work"]["agent"]["harness"].is_null() {
        v["work"]["agent"]
            .as_object_mut()
            .unwrap()
            .remove("harness");
    }
    Spec::parse(v)
}

fn harness(v: Value) -> Harness {
    serde_json::from_value(v).unwrap()
}

/// An empty folder that goes again.
struct Dir(PathBuf);
impl Dir {
    fn new() -> Dir {
        let dir = std::env::temp_dir().join(format!("deck-profile-{}", crate::runs::random()));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
    fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_profile_that_could_not_work_is_refused_by_the_field() {
    let fine = json!({ "tools": ["Read", "Skill", "Agent"], "needs": ["skill/review", "agent/helper", "command/git/sync", "mcp/docs"],
        "instructions": ["CLAUDE.md", "docs/rules.md"] });
    assert!(spec(fine).is_ok());
    assert!(spec(json!({})).is_ok() && spec(json!({ "tools": [] })).is_ok());
    assert!(
        spec(json!({ "needs": ["skill/review"] })).is_ok(),
        "all tools: Skill is one"
    );
    for (bad, says) in [
        (json!({ "tools": ["Read", "Read"] }), "twice"),
        (json!({ "tools": ["Agent", "Task"] }), "twice"),
        (json!({ "tools": ["Bash(git:*)"] }), "no name of a tool"),
        (json!({ "tools": ["Read,Bash"] }), "no name of a tool"),
        (json!({ "tools": ["mcp__docs__look"] }), "mcp/NAME"),
        (json!({ "tools": ["CronCreate"] }), "no bot has"),
        (
            json!({ "tools": ["Read"], "needs": ["skill/review"] }),
            "tool Skill",
        ),
        (
            json!({ "tools": ["Read"], "needs": ["agent/helper"] }),
            "tool Agent",
        ),
        (json!({ "needs": ["hook/x"] }), "the kinds are"),
        (json!({ "needs": ["skill/../x"] }), "KIND/NAME"),
        (json!({ "needs": ["skill"] }), "KIND/NAME"),
        (json!({ "instructions": ["../CLAUDE.md"] }), "inside"),
        (json!({ "instructions": ["/etc/passwd"] }), "inside"),
        (json!({ "instructions": ["a\\..\\b"] }), "inside"),
        (json!({ "skills": [] }), "unknown field"),
    ] {
        let why = spec(bad.clone()).unwrap_err();
        assert!(why.contains(says), "{bad}: {why}");
    }
    let mut v = serde_json::to_value(spec(json!({})).unwrap()).unwrap();
    v["work"]["agent"]["connectors"] = json!(["plugin:x:docs"]);
    assert!(Spec::parse(v).unwrap_err().contains("plugin"));
}

#[test]
fn an_older_server_refuses_the_bot_instead_of_giving_it_everything() {
    // The step as the releases before knew it.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Before {
        prompt: String,
        model: Option<String>,
        workspace: Option<String>,
        #[serde(default)]
        connectors: Vec<String>,
    }
    let step = |s: &Spec| serde_json::to_value(s.work.agent.as_ref().unwrap()).unwrap();
    let (with, without) = (spec(json!({})).unwrap(), spec(Value::Null).unwrap());
    let why = serde_json::from_value::<Before>(step(&with)).unwrap_err();
    assert!(why.to_string().contains("unknown field `harness`"), "{why}");
    serde_json::from_value::<Before>(step(&without)).unwrap();
    // One of contract 1 says which it needs, and an update to an older build names the bot.
    let mut first = serde_json::to_value(&with).unwrap();
    first["contract"] = json!(1);
    assert!(Spec::parse(first)
        .unwrap_err()
        .contains("work.agent.harness needs contract 2"));
    let old = crate::release::Target {
        version: "0.26.0-preview.24".into(),
        contract: 2,
    };
    assert!(!old.reads(&with) && old.reads(&without));
}

#[test]
fn only_what_a_profile_adds_is_a_new_right() {
    let none = Files::new();
    let gains = |a: Value, b: Value| spec(a).unwrap().gains(&none, &spec(b).unwrap(), &none);
    let small = json!({ "tools": ["Read"], "needs": ["mcp/docs"] });
    let line = |what: &str| format!("of its harness: {what}");
    // A bot without one has the one line it always had.
    let whole = format!("Claude Code with every tool and connector in {}", dir());
    assert_eq!(
        spec(Value::Null).unwrap().rights(&none),
        std::slice::from_ref(&whole)
    );
    let own = [whole, line("tool/Read"), line("mcp/docs")];
    assert_eq!(spec(small.clone()).unwrap().rights(&none), own);
    assert_eq!(spec(small.clone()).unwrap().whole_rights(&none), own);
    assert!(gains(Value::Null, small.clone()).is_empty());
    assert!(gains(Value::Null, json!({})).is_empty());
    assert!(gains(small.clone(), json!({ "tools": [] })).is_empty());
    assert_eq!(
        gains(small.clone(), Value::Null),
        ["everything of the user's harness"]
    );
    let wider = json!({ "tools": ["Read", "Bash"], "needs": ["mcp/docs", "mcp/db"], "instructions": ["CLAUDE.md"] });
    let more = [
        line("tool/Bash"),
        line("mcp/db"),
        line("instructions CLAUDE.md"),
    ];
    assert_eq!(gains(small.clone(), wider), more);
    let all = json!({ "needs": ["mcp/docs"] });
    assert_eq!(
        gains(small.clone(), all.clone()),
        [line("every tool of Claude Code")]
    );
    assert!(gains(all, small).is_empty());
}

#[test]
fn exactly_what_is_named_comes_with_the_servers_it_needs() {
    let have = |id: &str, needs: &[&str], broken: Option<&str>| Have {
        id: id.into(),
        hash: "h".into(),
        needs: needs.iter().map(|n| n.to_string()).collect(),
        broken: broken.map(str::to_string),
    };
    let all = [
        have(
            "user/skill/review",
            &["mcp/docs"],
            Some("docs was not seen"),
        ),
        have("acme-1/skill/review", &[], None),
        have("user/skill/post", &["mcp/claude_ai_Slack"], None),
        have("user/skill/plug", &["mcp/plugin_x_y"], None),
        have("user/agent/helper", &[], None),
        have("acme-1/agent/helper", &[], None),
        have("user/mcp/docs", &["program/docs"], None),
        have("user/mcp/db", &[], Some("program/db is not to be had here")),
        have("user/skill/reviewer", &[], None),
    ];
    let look = |id: &str| all.iter().find(|h| h.id == id).cloned();
    let scopes = ["acme-1".to_string()];
    let of = |needs: Value, connectors: &[&str]| {
        let connectors: Vec<String> = connectors.iter().map(|c| c.to_string()).collect();
        let found = resolve(
            &harness(json!({ "needs": needs })),
            &connectors,
            &scopes,
            &look,
        )?;
        Ok::<_, Vec<String>>(found.into_iter().map(|h| h.id).collect::<Vec<_>>())
    };
    let ids = of(json!(["skill/review", "agent/helper"]), &[]).unwrap();
    assert_eq!(
        ids,
        ["user/skill/review", "acme-1/agent/helper", "user/mcp/docs"]
    );
    // An ordinary server among the connectors comes from the node, one of the account does not.
    assert_eq!(
        of(json!([]), &["docs", "claude.ai Slack"]).unwrap(),
        ["user/mcp/docs"]
    );
    assert_eq!(
        of(json!(["skill/post"]), &["claude.ai Slack"]).unwrap(),
        ["user/skill/post"]
    );
    // Nothing by its likeness, and everything that is missing is told at once.
    let lacks = of(
        json!(["skill/revie", "mcp/db", "skill/post", "skill/plug"]),
        &[],
    )
    .unwrap_err();
    assert_eq!(lacks.len(), 4, "{lacks:?}");
    for (n, says) in [
        "skill/revie: it is not on this node",
        "program/db",
        "name it in work.agent.connectors",
        "takes no plugin",
    ]
    .iter()
    .enumerate()
    {
        assert!(lacks[n].contains(says), "{lacks:?}");
    }
}

#[test]
fn instructions_come_whole_from_the_bot_or_its_workspace_and_from_nowhere_else() {
    let d = Dir::new();
    d.write("bot/RULES.md", "of the bot");
    d.write("app/RULES.md", "of the app");
    d.write("app/docs/a.md", "é in full\n");
    d.write("secret.md", "SECRET");
    let (bot, app) = (d.0.join("bot"), d.0.join("app"));
    let of = |list: Value| instructions(&harness(json!({ "instructions": list })), &bot, &app);
    let (text, files) = of(json!(["RULES.md", "docs/a.md"])).unwrap();
    assert_eq!(
        text,
        "\n\n# RULES.md\n\nof the bot\n\n# docs/a.md\n\né in full"
    );
    assert_eq!(
        files[1],
        Text {
            path: "docs/a.md".into(),
            bytes: 11
        }
    );
    assert!(of(json!(["gone.md"])).unwrap_err().contains("gone.md"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(d.0.join("secret.md"), app.join("link.md")).unwrap();
        assert!(of(json!(["link.md"])).unwrap_err().contains("leads out"));
    }
    d.write("app/big.md", &"x".repeat(64 * 1024 - 5));
    assert!(of(json!(["RULES.md", "big.md"]))
        .unwrap_err()
        .contains("64 KB"));
}

#[test]
fn what_the_user_forbids_stays_forbidden() {
    let d = Dir::new();
    let home = d.0.join("home");
    d.write("home/settings.json", r#"{ "permissions": { "deny": ["Bash(rm:*)", "Read(~/.ssh/**)", "Skill(post)"], "allow": ["Bash"] },
        "hooks": { "PreToolUse": [{ "hooks": [] }], "Stop": [] }, "env": { "KEY": "SECRET" }, "apiKeyHelper": "x",
        "enabledPlugins": { "acme@market": true, "off@market": false } }"#);
    d.write(
        "app/.claude/settings.json",
        r#"{ "permissions": { "deny": ["Edit(/docs/**)"], "ask": ["Bash(git push:*)"] } }"#,
    );
    let local = d.write("app/.claude/settings.local.json", "");
    let app = d.0.join("app");
    let read = || theirs(&settings_files(&home, &[app.clone(), app.clone()]), &app);
    let t = read().unwrap();
    let docs = moved("Edit(/docs/**)", &[&app]).remove(0);
    if cfg!(unix) {
        assert_eq!(docs, format!("Edit(/{}/docs/**)", app.display()));
    }
    let deny = [
        "Bash(rm:*)",
        "Read(~/.ssh/**)",
        "Skill(post)",
        "Skill(kit:post)",
        docs.as_str(),
        "Bash(git push:*)",
    ];
    assert_eq!(t.deny, deny);
    assert!(t.guards());
    assert_eq!(t.hooks_off, ["PreToolUse"]);
    let left = t.left.join("\n");
    assert!(
        left.contains(": KEY") && left.contains("acme@market") && left.contains("apiKeyHelper"),
        "{left}"
    );
    assert!(
        !left.contains("SECRET") && !left.contains("off@market"),
        "{left}"
    );
    assert_eq!(
        moved("Read(/x)", &[Path::new(r"C:\Srv\app")]),
        ["Read(//c/Srv/app/x)"]
    );

    // ICE as it was, beside it.
    let ice = json!({ "hooks": { "PreToolUse": [1] } });
    let all = settings(&ice, Some(&["docs".to_string()]), &t.deny);
    assert_eq!(all["hooks"], ice["hooks"]);
    assert_eq!(all["permissions"]["deny"], json!(deny));
    assert_eq!(all["allowedMcpServers"], json!([{ "serverName": "docs" }]));
    // Older ones drop a file with such a name in it, and ICE with it.
    assert!(settings(&ice, Some(&["my docs".to_string()]), &[])["allowedMcpServers"].is_null());
    assert!(settings(&ice, None, &[])["allowedMcpServers"].is_null());

    for bad in ["{", "[]", r#"{ "permissions": { "deny": "Bash" } }"#] {
        std::fs::write(&local, bad).unwrap();
        assert!(read().unwrap_err().contains("settings.local.json"), "{bad}");
    }
    let known = json!({ "claudeAiMcpEverConnected": ["claude.ai Slack", "claude.ai Mail Box"] });
    assert_eq!(
        others_of_account(&known, &["claude.ai Slack".into()]),
        ["mcp__claude_ai_Mail_Box"]
    );
}

#[test]
fn what_is_switched_off_there_is_not_given_to_a_bot() {
    let d = Dir::new();
    let app = d.0.join("app");
    d.write("app/x", "");
    let read = |text: &str| {
        d.write("home/settings.json", text);
        theirs(
            &settings_files(&d.0.join("home"), std::slice::from_ref(&app)),
            &app,
        )
    };
    let off = read(r#"{ "permissions": { "disableBypassPermissionsMode": "disable" } }"#);
    assert!(off.unwrap_err().contains("switches off bypassPermissions"));

    let have = |id: &str| Have {
        id: id.into(),
        ..Default::default()
    };
    let found = [
        have("mcp/docs"),
        have("project:acme/mcp/wiki"),
        have("skill/look"),
    ];
    let slack = ["claude.ai Slack".to_string()];
    let t = read(r#"{ "disabledMcpjsonServers": ["wiki", "other"], "deniedMcpServers": [{ "serverName": "claude.ai Slack" }] }"#).unwrap();
    let why = t.forbids(&found, &slack).join("\n");
    assert!(
        why.contains("mcp/wiki") && why.contains("mcp/claude.ai Slack"),
        "{why}"
    );
    assert!(!why.contains("docs") && !why.contains("other"), "{why}");
    assert!(t.forbids(&found[..1], &[]).is_empty());

    let t =
        read(r#"{ "deniedMcpServers": [{ "serverUrl": "https://*.example.com/*" }] }"#).unwrap();
    assert!(t.forbids(&found, &[])[0].contains("cannot be told"));
    assert!(t.forbids(&found[2..], &[]).is_empty());
}

#[test]
fn without_a_profile_the_start_is_what_it_always_was() {
    let start = Start {
        mode: "bypassPermissions",
        ice: "/d/.ice-hook.json",
        system: Some("SYS"),
        ..Default::default()
    };
    let before = [
        "-p",
        "--no-session-persistence",
        "--permission-mode",
        "bypassPermissions",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--settings",
        "/d/.ice-hook.json",
        "--disallowedTools",
        "AskUserQuestion,CronCreate,ScheduleWakeup",
    ];
    let mut all = before.to_vec();
    all.extend(["--append-system-prompt", "SYS"]);
    assert_eq!(args(&start), all);
    let mut all = before.to_vec();
    all[3] = "plan";
    all.extend(["--add-dir", "/also", "--model", "opus"]);
    let look = Start {
        mode: "plan",
        also: Some("/also"),
        model: Some("opus"),
        system: None,
        ..start
    };
    assert_eq!(args(&look), all);
    assert_eq!(
        args(&Start {
            model: Some(""),
            also: None,
            ..look
        })
        .len(),
        before.len()
    );
    assert!(env(None).is_empty());
}

#[test]
fn a_profile_starts_with_its_own_files_and_nothing_of_the_users() {
    let at = Placed {
        settings: "/k/settings.json".into(),
        plugin: "/k/plugin".into(),
        mcp: "/k/mcp.json".into(),
        system: "/k/system.md".into(),
        tmp: "/t".into(),
    };
    let h = harness(json!({ "tools": ["Read", "Agent"] }));
    let start = Start {
        mode: "bypassPermissions",
        ice: "/d/.ice-hook.json",
        system: Some("SYS"),
        also: Some("/also"),
        own: Some((&h, &at)),
        ..Default::default()
    };
    let all = args(&start);
    let after = |flag: &str| {
        all.iter()
            .position(|a| a == flag)
            .map(|n| all[n + 1].as_str())
    };
    assert_eq!(after("--settings"), Some("/k/settings.json"));
    assert_eq!(after("--setting-sources"), Some(""));
    assert_eq!(after("--plugin-dir"), Some("/k/plugin"));
    assert_eq!(after("--mcp-config"), Some("/k/mcp.json"));
    assert_eq!(after("--tools"), Some("Read,Task"));
    assert_eq!(
        after("--disallowedTools"),
        Some("AskUserQuestion,CronCreate,ScheduleWakeup,Monitor,PushNotification")
    );
    assert_eq!(after("--append-system-prompt-file"), Some("/k/system.md"));
    assert!(all.contains(&"--strict-mcp-config".to_string()));
    assert!(!all
        .iter()
        .any(|a| a == "--add-dir" || a == "SYS" || a.contains(".ice-hook")));
    let slack = ["claude.ai Slack".to_string()];
    let account = args(&Start {
        connectors: &slack,
        ..start
    });
    assert!(!account.contains(&"--strict-mcp-config".to_string()));
    let none = harness(json!({ "tools": [] }));
    let none = args(&Start {
        own: Some((&none, &at)),
        ..start
    });
    assert_eq!(
        none.iter()
            .position(|a| a == "--tools")
            .map(|n| none[n + 1].as_str()),
        Some("")
    );
    let every = harness(json!({}));
    assert!(!args(&Start {
        own: Some((&every, &at)),
        ..start
    })
    .contains(&"--tools".to_string()));
    let env = env(Some(&at));
    assert_eq!(env.iter().filter(|(_, v)| v == "1").count(), 3);
    assert_eq!(env.iter().filter(|(_, v)| v == "/t").count(), 3);
}

fn init() -> Value {
    json!({
        "claude_code_version": "2.1.358", "tools": ["Task", "Read", "Skill", "mcp__docs__look"],
        "skills": ["kit:review", "doctor"], "slash_commands": ["kit:review", "kit:git:sync", "compact"],
        "agents": ["Explore", "kit:helper"], "mcp_servers": [{ "name": "docs", "status": "connected" }],
        "plugins": [{ "name": "kit", "path": "/k/plugin" }, { "name": "own", "path": "builtin" }],
    })
}

fn given() -> Given {
    let items = [
        "skill/review",
        "agent/helper",
        "command/git/sync",
        "mcp/docs",
    ];
    Given {
        items: items.map(|i| (i.to_string(), format!("h-{i}"))).into(),
        skills: vec!["review".into(), "mine".into()],
        agents: vec!["Explore".into(), "ua".into()],
        ..Default::default()
    }
}

#[test]
fn init_is_the_truth_and_every_difference_has_a_name() {
    let h = harness(
        json!({ "tools": ["Agent", "Read", "Skill"], "needs": ["skill/review", "agent/helper", "command/git/sync", "mcp/docs"] }),
    );
    let (has, ok) = verdict(&h, &[], &given(), &init());
    assert_eq!(ok, Ok(()));
    let got = &has["got"];
    assert_eq!(got["tools"], json!(["Agent", "Read", "Skill"]));
    assert_eq!(got["skills"], json!(["review"]));
    assert_eq!(got["agents"], json!(["helper"]));
    assert_eq!(got["commands"], json!(["git/sync"]));
    assert_eq!(got["servers"], json!(["docs"]));
    assert_eq!(has["own"], json!(["doctor"]));

    let why = |at: &str, v: Value| {
        let mut i = init();
        i[at] = v;
        verdict(&h, &[], &given(), &i).1.unwrap_err()
    };
    let server = |name: &str, status: &str| json!([{ "name": "docs", "status": "connected" }, { "name": name, "status": status }]);
    for (at, v, says) in [
        ("claude_code_version", json!("2.1.49"), "2.1.49 is too old"),
        (
            "claude_code_version",
            Value::Null,
            "does not say its version",
        ),
        ("memory_paths", json!({ "auto": "/m" }), "memory"),
        ("tools", json!(["Task", "Read"]), "no tool Skill"),
        (
            "tools",
            json!(["Task", "Read", "Skill", "Bash"]),
            "the tool Bash is there",
        ),
        ("skills", json!(["kit:review", "mine"]), "the Skill mine"),
        (
            "skills",
            json!(["kit:review", "acme:x"]),
            "the Skill acme:x",
        ),
        ("agents", json!(["kit:helper", "ua"]), "the agent ua"),
        ("agents", json!(["Explore"]), "agent/helper"),
        ("slash_commands", json!(["kit:review"]), "command/git/sync"),
        (
            "mcp_servers",
            json!([{ "name": "docs", "status": "failed" }]),
            "docs is not connected (failed)",
        ),
        ("mcp_servers", json!([]), "docs is not among"),
        (
            "mcp_servers",
            server("umcp", "connected"),
            "the server umcp is there",
        ),
        (
            "plugins",
            json!([{ "name": "acme", "path": "/p" }]),
            "the plugin acme",
        ),
    ] {
        let said = why(at, v);
        assert!(said.contains(says), "{at}: {said}");
    }
    let mut old = init();
    old["claude_code_version"] = json!("2.1.50");
    assert_eq!(verdict(&h, &[], &given(), &old).1, Ok(()));

    // A rule of the user's took it: that is what is said.
    let mut forbids = given();
    forbids.theirs.deny = vec!["Skill".into()];
    let mut i = init();
    i["tools"] = json!(["Task", "Read"]);
    assert!(verdict(&h, &[], &forbids, &i)
        .1
        .unwrap_err()
        .contains("forbidden by the settings"));

    // Another connector of the account may be there when nothing of it can be called.
    let slack = ["claude.ai Slack".to_string()];
    let mut i = init();
    i["mcp_servers"] = json!([{ "name": "docs", "status": "pending" }, { "name": "claude.ai Slack", "status": "connected" }, { "name": "claude.ai Mail", "status": "connected" }]);
    assert!(verdict(&h, &slack, &given(), &i)
        .1
        .unwrap_err()
        .contains("claude.ai Mail"));
    let mut denies = given();
    denies.theirs.deny = vec!["mcp__claude_ai_Mail".into()];
    let (has, ok) = verdict(&h, &slack, &denies, &i);
    assert_eq!(ok, Ok(()));
    assert!(
        has["unverified"]
            .to_string()
            .contains("mcp/docs still connects"),
        "{has}"
    );
}

#[test]
fn a_call_is_known_by_name_and_never_by_what_it_was_given() {
    let servers = ["claude.ai Slack", "docs", "docs__v2"].map(String::from);
    for (name, input, is) in [
        ("Read", json!({ "file_path": "/secret" }), "Read"),
        (
            "Task",
            json!({ "subagent_type": "kit:helper", "prompt": "secret" }),
            "agent/helper",
        ),
        ("Agent", json!({}), "Agent"),
        (
            "Skill",
            json!({ "skill": "kit:review", "args": "secret" }),
            "skill/review",
        ),
        ("Skill", json!({ "command": "/mine secret" }), "skill/mine"),
        (
            "mcp__claude_ai_Slack__send",
            json!({}),
            "mcp/claude.ai Slack",
        ),
        ("mcp__docs__v2__look", json!({}), "mcp/docs__v2"),
        ("mcp__docs__look", json!({}), "mcp/docs"),
        ("mcp__other__look", json!({}), "mcp/other"),
    ] {
        assert_eq!(used(name, &input, &servers), is);
    }
    assert!(has_command(&init(), "review", true) && !has_command(&init(), "review", false));
}

#[test]
fn what_it_had_is_kept_once_and_another_content_shows() {
    let has = |hash: &str, more: &str| json!({ "got": { "tools": ["Read"] }, "own": [], "unverified": [more], "hashes": { "skill/review": hash } });
    let first = heard(&Known::new(), 1, &has("a", ""), true).unwrap();
    assert!(heard(&first, 1, &has("a", "docs still connects"), false).is_none());
    let second = heard(&first, 1, &has("b", ""), false).unwrap();
    let s = spec(json!({ "tools": ["Read"] })).unwrap();
    let shows = |known: &Known| shown(&s, known.get(&1)).unwrap()["changed"].clone();
    assert_eq!(
        (shows(&first), shows(&second)),
        (json!([]), json!(["skill/review"]))
    );
    // Looked at again, it is what the user has seen.
    assert_eq!(
        shows(&heard(&second, 1, &has("b", ""), true).unwrap()),
        json!([])
    );
    let many = (2..9).fold(second, |k, v| heard(&k, v, &has("a", ""), true).unwrap());
    assert_eq!(many.keys().copied().collect::<Vec<_>>(), [4, 5, 6, 7, 8]);
    assert_eq!(shown(&spec(Value::Null).unwrap(), None), None);
    assert_eq!(
        shown(&s, None).unwrap()["asked"],
        json!({ "tools": ["Read"] })
    );
}
