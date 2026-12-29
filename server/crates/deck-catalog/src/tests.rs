//! The roles from the outside: `ops::call` over the catalogue on disk.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{json, Value};

use crate::item::{Body, Kind, Origin, Role, Version};
use crate::ops::{call, Agent, By, Clean};
use crate::resolve::{assign, resolved};
use crate::store::{Catalogue, Error, Put};
use crate::{builtin, Disk};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static N: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "deck-catalog-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        Dir(dir)
    }
    fn open(&self) -> Disk {
        Disk::new(self.0.clone())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn agent(task: &str) -> By {
    By::Agent(Agent {
        task: Some(task.into()),
        ..Default::default()
    })
}

fn ask(all: &Disk, by: &By, method: &str, params: Value) -> Result<Value, Error> {
    let clean = Clean {
        text: &|text| {
            text.replace("hunter2", "[secret]")
                .replace("backend", "[team]")
        },
        secret: &|text| text.contains("hunter2"),
    };
    call(all, method, &params, by, &|_| Vec::new(), clean, 7).expect(method)
}

#[test]
fn a_new_version_is_kept_without_the_secrets_in_it() {
    let dir = Dir::new();
    let all = dir.open();
    let me = agent("t1");
    let said = |id: &str| {
        json!({ "id": id, "title": "T hunter2", "note": "N hunter2", "role": {
            "purpose": "P hunter2", "instructions": "I hunter2", "accept": ["A hunter2"] } })
    };
    ask(&all, &me, "create", said("sql")).unwrap();
    assert!(ask(&all, &me, "create", said("sql-hunter2")).is_err());
    for (field, bad) in [
        ("prefer", json!(["one/hunter2"])),
        ("needs", json!(["user/skill/hunter2"])),
        ("scope", json!("hunter2")),
        ("parent", json!("hunter2")),
    ] {
        let mut new = said("bad");
        new["role"][field] = bad;
        let Err(Error::Invalid(why)) = ask(&all, &me, "create", new) else {
            panic!("{field}");
        };
        assert!(why.starts_with(field) && !why.contains("hunter2"), "{why}");
    }
    // What is no secret stays in a name, also where it goes out of a text.
    let mut names = said("names");
    names["role"]["prefer"] = json!(["one/backend"]);
    names["role"]["scope"] = json!("backend");
    let kept = ask(&all, &By::User, "create", names).unwrap();
    assert_eq!(kept["version"]["body"]["prefer"], json!(["one/backend"]));
    assert_eq!(kept["version"]["body"]["scope"], "backend");
    let mut edit = said("sql");
    edit["revision"] = json!(all.get(Kind::Role, "sql").unwrap().revision);
    ask(&all, &me, "edit", edit).unwrap();
    let clone = json!({ "id": "sql", "as": "two", "title": "C hunter2" });
    ask(&all, &me, "clone", clone).unwrap();
    let mut file = ask(&all, &me, "export", json!({ "id": "sql" })).unwrap();
    file["title"] = json!("F hunter2");
    file["version"]["body"]["instructions"] = json!("F hunter2");
    ask(&all, &me, "import", json!({ "role": file, "as": "three" })).unwrap();
    for id in ["sql", "two", "three"] {
        let item = all.get(Kind::Role, id).unwrap();
        let mut kept = json!(item).to_string();
        for n in 1..=item.last {
            kept += &json!(all.version(Kind::Role, id, n).unwrap()).to_string();
        }
        assert!(
            kept.contains("[secret]") && !kept.contains("hunter2"),
            "{kept}"
        );
    }
}

fn user(all: &Disk, method: &str, params: Value) -> Value {
    ask(all, &By::User, method, params).unwrap_or_else(|e| panic!("{method}: {e}"))
}

#[test]
fn an_agent_makes_a_role_and_a_special_one_and_sees_what_a_parent_changed() {
    let dir = Dir::new();
    let all = dir.open();
    builtin::install(&all, 1).unwrap();
    assert_eq!(all.list(Kind::Role).unwrap().len(), builtin::IDS.len());
    let me = agent("t1");
    let role = json!({"purpose": "Writes queries", "instructions": "Look at the plan.",
        "accept": ["has an index"], "limits": {"minutes": 60}});
    ask(&all, &me, "create", json!({"id": "sql", "role": role})).unwrap();
    let role = json!({"parent": "sql", "instructions": "Mind the vacuum.",
        "accept": ["has a test"], "limits": {"minutes": 90, "attempts": 2}});
    let show = ask(&all, &me, "create", json!({"id": "sql-pg", "role": role})).unwrap();
    let whole = &show["resolved"]["role"];
    assert_eq!(whole["purpose"], "Writes queries");
    assert_eq!(
        whole["instructions"],
        "Look at the plan.\n\nMind the vacuum."
    );
    assert_eq!(whole["accept"], json!(["has an index", "has a test"]));
    assert_eq!(whole["limits"]["minutes"], 60);
    assert_eq!(whole["limits"]["attempts"], 2);

    let same = json!({"id": "sql-pg", "from": 1, "to": 1});
    assert_eq!(
        ask(&all, &me, "diff", same.clone()).unwrap()["fields"],
        json!([])
    );
    let edit = json!({"id": "sql", "revision": 1, "role": {"purpose": "Mends queries"}});
    ask(&all, &me, "edit", edit).unwrap();
    let seen = ask(&all, &me, "diff", same).unwrap();
    assert_eq!(
        seen["fields"],
        json!([
            {"field": "purpose", "before": "Writes queries", "after": "Mends queries"},
            {"field": "parent", "before": "sql@1", "after": "sql@2"}
        ])
    );
    let typo = json!({"id": "x", "role": {"purpose": "p", "instruction": "lost"}});
    assert!(matches!(
        ask(&all, &me, "create", typo),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn a_change_on_an_older_revision_and_two_at_once_are_conflicts() {
    let dir = Dir::new();
    user(
        &dir.open(),
        "create",
        json!({"id": "a", "role": {"purpose": "p"}}),
    );
    let edit = |n: u32| {
        let role = json!({"purpose": format!("p{n}")});
        ask(
            &dir.open(),
            &By::User,
            "edit",
            json!({"id": "a", "revision": 1, "role": role}),
        )
    };
    let won = std::thread::scope(|s| {
        let all: Vec<_> = (0..8).map(|n| s.spawn(move || edit(n))).collect();
        let all = all.into_iter().map(|t| t.join().unwrap());
        all.filter(|r| match r {
            Ok(_) => true,
            Err(e) => {
                assert_eq!(*e, Error::Conflict { revision: 2 });
                false
            }
        })
        .count()
    });
    assert_eq!(won, 1);
    let item = dir.open().get(Kind::Role, "a").unwrap();
    assert_eq!((item.last, item.revision), (2, 2));
}

#[test]
fn a_way_back_gives_the_same_hash() {
    let dir = Dir::new();
    let all = dir.open();
    let first = user(
        &all,
        "create",
        json!({"id": "a", "role": {"purpose": "one"}}),
    );
    let edit = json!({"id": "a", "revision": 1, "role": {"purpose": "two"}});
    let second = user(&all, "edit", edit);
    assert_ne!(first["resolved"]["hash"], second["resolved"]["hash"]);
    let back = json!({"id": "a", "revision": 2, "version": 1});
    let back = user(&dir.open(), "rollback", back);
    assert_eq!(first["resolved"], back["resolved"]);
    assert_eq!(first["version"], back["version"]);
    assert_eq!(back["item"]["last"], 2);
}

#[test]
fn a_pin_keeps_automatic_changes_out_and_an_archive_only_the_choice() {
    let dir = Dir::new();
    let all = dir.open();
    user(&all, "create", json!({"id": "a", "role": {"purpose": "p"}}));
    user(
        &all,
        "pin",
        json!({"id": "a", "revision": 1, "pinned": true}),
    );
    let edit = json!({"id": "a", "revision": 2, "role": {"purpose": "q"}});
    assert!(matches!(
        ask(&all, &agent("t"), "edit", edit.clone()),
        Err(Error::Invalid(_))
    ));
    let free = json!({"id": "a", "revision": 2, "pinned": false});
    assert!(matches!(
        ask(&all, &agent("t"), "pin", free),
        Err(Error::UsersOwn(_))
    ));
    user(&all, "edit", edit);
    let working = assign(&all, "a", None, None).unwrap();
    let show = user(&all, "archive", json!({"id": "a", "revision": 3}));
    assert_eq!(show["item"]["state"], "archived");
    assert!(assign(&all, "a", None, None).is_err());
    // What works under it goes on with what it was given, and history is there.
    assert_eq!(resolved(&all, "a", 0).unwrap(), working);
    assert_eq!(show["versions"].as_array().unwrap().len(), 2);
}

#[test]
fn an_agents_role_is_for_its_task_until_the_user_takes_it() {
    let dir = Dir::new();
    let all = dir.open();
    let made = json!({"id": "a", "role": {"purpose": "p"}});
    ask(&all, &agent("t1"), "create", made).unwrap();
    assert!(assign(&all, "a", Some("t1"), None).is_ok());
    assert!(assign(&all, "a", Some("t2"), None).is_err());
    // Neither does it get around by a parent.
    let below = json!({"id": "b", "role": {"parent": "a"}});
    user(&all, "create", below);
    assert!(assign(&all, "b", Some("t2"), None).is_err());
    let back = json!({"id": "a", "revision": 1, "version": 1});
    user(&all, "rollback", back);
    assert!(assign(&all, "a", Some("t2"), None).is_ok());
    assert!(assign(&all, "b", Some("t2"), None).is_ok());
    // From now on it is the user's: the agent's next version waits.
    let edit = json!({"id": "a", "revision": 2, "role": {"purpose": "q"}});
    let show = ask(&all, &agent("t1"), "edit", edit).unwrap();
    assert_eq!(
        (&show["item"]["active"], &show["version"]["n"]),
        (&json!(1), &json!(2))
    );
    let gone = json!({"id": "a", "revision": 3});
    assert!(matches!(
        ask(&all, &agent("t1"), "delete", gone),
        Err(Error::UsersOwn(_))
    ));
}

#[test]
fn an_import_counts_for_nobody_until_it_is_taken() {
    let dir = Dir::new();
    let all = dir.open();
    user(&all, "create", json!({"id": "a", "role": {"purpose": "p"}}));
    let role = user(&all, "export", json!({"id": "a"}));
    let show = user(&all, "import", json!({"role": role, "as": "b"}));
    assert_eq!(
        (&show["item"]["active"], &show["version"]["n"]),
        (&json!(0), &json!(1))
    );
    assert!(assign(&all, "b", Some("t"), None).is_err());
    user(
        &all,
        "rollback",
        json!({"id": "b", "revision": 1, "version": 1}),
    );
    assert!(assign(&all, "b", Some("t"), None).is_ok());
    let mut other = role.clone();
    other["format"] = json!("deck-role/9");
    let import = json!({"role": other, "as": "c"});
    assert!(matches!(
        ask(&all, &By::User, "import", import),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn circles_long_chains_and_a_used_parent_are_refused() {
    let dir = Dir::new();
    let all = dir.open();
    let role = |id: &str, parent: Option<&str>| json!({"id": id, "role": {"purpose": "p", "parent": parent}});
    user(&all, "create", role("a", None));
    user(&all, "create", role("b", Some("a")));
    user(&all, "create", role("c", Some("b")));
    let refused = |method: &str, params: Value| match ask(&all, &By::User, method, params) {
        Err(Error::Invalid(why)) => why,
        r => panic!("{r:?}"),
    };
    assert!(refused("create", role("d", Some("c"))).contains("more than 2"));
    assert!(refused("create", role("d", Some("x"))).contains("not there"));
    let edit = |parent: &str| json!({"id": "a", "revision": 1, "role": {"parent": parent}});
    assert!(refused("edit", edit("c")).contains("circle"));
    // `a` alone would be fine below `z`; `c` would then have three above it.
    user(&all, "create", role("z", None));
    assert!(refused("edit", edit("z")).contains("more than 2"));
    let gone = json!({"id": "a", "revision": 1});
    let used = Err(Error::Used(vec!["b".into()]));
    assert_eq!(ask(&all, &By::User, "delete", gone.clone()), used);
    let by_task = call(
        &all,
        "delete",
        &json!({"id": "c", "revision": 1}),
        &By::User,
        &|_| vec!["t1".into()],
        Clean {
            text: &|t| t.into(),
            secret: &|_| false,
        },
        7,
    );
    assert_eq!(by_task, Some(Err(Error::Used(vec!["t1".into()]))));
    user(&all, "delete", json!({"id": "c", "revision": 1}));
    assert_eq!(all.get(Kind::Role, "c"), Err(Error::Missing));
}

#[test]
fn a_new_build_brings_a_version_and_an_edit_stays() {
    let dir = Dir::new();
    let all = dir.open();
    let old = |id: &str| Put {
        kind: Kind::Role,
        id: id.into(),
        title: id.into(),
        revision: None,
        version: Version {
            n: 0,
            at_ms: 1,
            origin: Origin::Builtin,
            note: String::new(),
            from: None,
            hash: String::new(),
            parents: Vec::new(),
            body: Body::Role(Role {
                purpose: "of an older build".into(),
                ..Default::default()
            }),
        },
        active: true,
    };
    for id in ["critic", "tester", "reviewer"] {
        all.put(old(id)).unwrap();
    }
    let mine = json!({"id": "critic", "revision": 1, "role": {"purpose": "mine"}});
    user(&all, "edit", mine);
    user(&all, "pin", json!({"id": "tester", "revision": 1}));
    builtin::install(&all, 2).unwrap();
    let state = |id: &str| {
        let i = all.get(Kind::Role, id).unwrap();
        (i.active, i.last)
    };
    assert_eq!(state("critic"), (2, 3));
    assert_eq!(state("tester"), (1, 2));
    assert_eq!(state("reviewer"), (2, 2));
    // Again, and as an older build would do it: nothing.
    builtin::install(&all, 3).unwrap();
    assert_eq!(state("critic"), (2, 3));
    let gone = json!({"id": "critic", "revision": 3});
    assert!(matches!(
        ask(&all, &By::User, "delete", gone),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn what_was_cut_short_was_never_there_and_ids_stay_inside() {
    let dir = Dir::new();
    let all = dir.open();
    user(&all, "create", json!({"id": "a", "role": {"purpose": "p"}}));
    // The version is on disk, item.json does not know of it.
    let versions = dir.0.join("role/a/versions");
    std::fs::write(versions.join("2.json"), "{").unwrap();
    std::fs::create_dir_all(dir.0.join("role/half/versions")).unwrap();
    assert_eq!(all.list(Kind::Role).unwrap().len(), 1);
    assert_eq!(all.version(Kind::Role, "a", 2), Err(Error::Missing));
    let edit = json!({"id": "a", "revision": 1, "role": {"purpose": "q"}});
    assert_eq!(user(&all, "edit", edit)["version"]["n"], 2);
    for id in ["..", "../x", "a/b", "C:x", ""] {
        let r = ask(
            &all,
            &By::User,
            "create",
            json!({"id": id, "role": {"purpose": "p"}}),
        );
        assert!(matches!(r, Err(Error::Invalid(_))), "{id}");
        assert!(matches!(all.get(Kind::Role, id), Err(Error::Invalid(_))));
    }
    // A broken file is an error, not a role that is not there.
    std::fs::write(dir.0.join("role/a/item.json"), "{").unwrap();
    assert!(matches!(all.get(Kind::Role, "a"), Err(Error::Disk(_))));
}

#[test]
fn an_import_does_not_believe_the_file_about_itself() {
    let dir = Dir::new();
    let all = dir.open();
    user(&all, "create", json!({"id": "a", "role": {"purpose": "p"}}));
    let mut file = user(&all, "export", json!({"id": "a"}));
    file["pinned"] = json!(true);
    file["taken"] = json!([1]);
    file["version"]["taken"] = json!(true);
    for (n, (by, origin)) in [
        (By::User, json!({"by": "import", "task": null})),
        (agent("t1"), json!({"by": "import", "task": "t1"})),
    ]
    .iter()
    .enumerate()
    {
        for claims in [json!({"by": "user"}), json!({"by": "builtin"})] {
            file["version"]["origin"] = claims.clone();
            let id = format!("b{n}-{}", claims["by"].as_str().unwrap());
            let show = ask(&all, by, "import", json!({"role": file, "as": id})).unwrap();
            assert_eq!(show["version"]["origin"], *origin);
            assert_eq!(show["item"]["active"], 0);
            assert_eq!(show["item"]["pinned"], false);
            assert!(show["item"].get("taken").is_none());
            assert!(assign(&all, &id, Some("t2"), None).is_err());
            assert_eq!(assign(&all, &id, Some("t1"), None).is_ok(), n == 1);
        }
    }
}

#[test]
fn an_edit_is_made_on_the_version_that_was_open() {
    let dir = Dir::new();
    let all = dir.open();
    let role = json!({"purpose": "one", "result": "r1"});
    user(&all, "create", json!({"id": "a", "role": role}));
    let role = json!({"purpose": "two", "result": "r2"});
    user(
        &all,
        "edit",
        json!({"id": "a", "revision": 1, "role": role}),
    );
    let old = json!({"id": "a", "revision": 2, "version": 1, "role": {"accept": ["x"]}});
    let show = user(&all, "edit", old.clone());
    let body = &show["version"]["body"];
    assert_eq!(
        (&body["purpose"], &body["result"]),
        (&json!("one"), &json!("r1"))
    );
    assert_eq!(
        (&show["version"]["from"], &show["version"]["n"]),
        (&json!(1), &json!(3))
    );
    let moved = Err(Error::Conflict { revision: 3 });
    assert_eq!(ask(&all, &By::User, "edit", old), moved);
}

#[test]
fn an_agent_reads_and_copies_only_what_it_could_be_given() {
    let dir = Dir::new();
    let all = dir.open();
    builtin::install(&all, 1).unwrap();
    let made = json!({"id": "a", "role": {"purpose": "secret of t1"}});
    ask(&all, &agent("t1"), "create", made).unwrap();
    let scoped = json!({"id": "p", "role": {"purpose": "p", "scope": "app-1"}});
    user(&all, "create", scoped);
    // A version that waits, on a role everybody has.
    let edit = json!({"id": "critic", "revision": 1, "role": {"purpose": "secret of t1"}});
    ask(&all, &agent("t1"), "edit", edit).unwrap();
    let of = |project: Option<&str>, hidden| {
        By::Agent(Agent {
            task: Some("t2".into()),
            project: project.map(Into::into),
            hidden,
        })
    };
    let (here, there) = (of(Some("app-1"), false), of(Some("app-2"), false));
    let count = |by: &By| {
        let list = ask(&all, by, "list", json!({})).unwrap();
        list["roles"].as_array().unwrap().len()
    };
    let every = builtin::IDS.len();
    assert_eq!((count(&here), count(&there)), (every + 1, every));
    assert_eq!(count(&of(Some("app-1"), true)), 0);
    assert_eq!(count(&By::User), every + 2);
    for (id, by) in [("a", &here), ("p", &there), ("critic", &of(None, true))] {
        for (method, params) in [
            ("show", json!({"id": id})),
            ("export", json!({"id": id})),
            ("diff", json!({"id": id, "from": 1, "to": 1})),
            ("clone", json!({"id": id, "as": "mine"})),
            ("edit", json!({"id": id, "revision": 1, "role": {}})),
            ("pin", json!({"id": id, "revision": 1})),
        ] {
            assert_eq!(
                ask(&all, by, method, params),
                Err(Error::Missing),
                "{method} {id}"
            );
        }
    }
    let second = json!({"id": "critic", "version": 2, "as": "mine"});
    assert_eq!(
        ask(&all, &here, "show", second.clone()),
        Err(Error::Missing)
    );
    assert_eq!(ask(&all, &here, "clone", second), Err(Error::Missing));
    let critic = ask(&all, &here, "show", json!({"id": "critic"})).unwrap();
    assert!(!critic.to_string().contains("secret"));
    assert_eq!(critic["versions"].as_array().unwrap().len(), 1);
    assert!(ask(&all, &here, "clone", json!({"id": "p", "as": "mine"})).is_ok());
}

#[test]
fn an_agent_without_a_task_owns_nothing() {
    let dir = Dir::new();
    let all = dir.open();
    let nobody = By::Agent(Agent::default());
    let made = json!({"id": "a", "role": {"purpose": "p"}});
    ask(&all, &nobody, "create", made).unwrap();
    for (method, params) in [
        ("delete", json!({"id": "a", "revision": 1})),
        ("archive", json!({"id": "a", "revision": 1})),
        ("edit", json!({"id": "a", "revision": 1, "role": {}})),
    ] {
        assert!(ask(&all, &nobody, method, params).is_err(), "{method}");
    }
    assert_eq!(all.get(Kind::Role, "a").unwrap().revision, 1);
}

#[test]
fn another_tasks_import_stays_as_it_was() {
    let dir = Dir::new();
    let all = dir.open();
    user(&all, "create", json!({"id": "a", "role": {"purpose": "p"}}));
    let file = user(&all, "export", json!({"id": "a"}));
    let import = json!({"role": file, "as": "b"});
    ask(&all, &agent("t1"), "import", import).unwrap();
    let edit = json!({"id": "b", "revision": 1, "role": {"purpose": "q"}});
    assert_eq!(ask(&all, &agent("t2"), "edit", edit), Err(Error::Missing));
    assert!(assign(&all, "b", Some("t1"), None).is_ok());
}
