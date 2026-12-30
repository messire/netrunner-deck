//! The walls with real programs. A machine without Landlock cannot run
//! these; `DECK_NEEDS_WALLS=1` (CI) makes that a failure.

use crate::run::{run, End, Job, Outcome};
use crate::sandbox::{support, sweep, Walls};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

thread_local! {
    /// Plays an older kernel.
    pub(super) static AT_MOST: std::cell::Cell<i64> = const { std::cell::Cell::new(i64::MAX) };
}

struct Box_ {
    dir: PathBuf,
    walls: Walls,
    secrets: Vec<(String, String)>,
    timeout: u64,
}

impl Drop for Box_ {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn walls() -> Option<Box_> {
    if let Err(e) = support() {
        assert!(std::env::var_os("DECK_NEEDS_WALLS").is_none(), "{e}");
        eprintln!("skipped: {e}");
        return None;
    }
    // Not in /tmp only by name: a folder next to it plays the user's files.
    let dir = std::env::temp_dir().join(format!("deck-walls-{}", crate::runs::random()));
    for d in ["package", "data", "other"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("other/private"), "PRIVATE").unwrap();
    let walls = Walls {
        network: false,
        read: vec![],
        // The limit counts all of the user's tasks: the tests that run at the
        // same time would take a small one from each other.
        processes: 512,
        memory_mb: 512,
    };
    Some(Box_ {
        dir,
        walls,
        secrets: vec![],
        timeout: 10,
    })
}

impl Box_ {
    fn sh(&self, script: &str) -> (Outcome, String) {
        self.program(&["sh", "-c", script])
    }
    fn program(&self, argv: &[&str]) -> (Outcome, String) {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        let mut text = String::new();
        let out = run(
            &Job {
                argv: &argv,
                package: &self.dir.join("package"),
                data: &self.dir.join("data"),
                step: "check",
                trial: false,
                input: "{}".into(),
                secrets: &self.secrets,
                walls: self.walls.clone(),
                timeout: Some(Duration::from_secs(self.timeout)),
                output_max: 64 * 1024,
                mark: &format!("{};", self.dir.display()),
                stop: Arc::new(AtomicBool::new(false)),
            },
            |l| {
                text.push_str(l);
                text.push('\n');
            },
        );
        (out.unwrap(), text)
    }
}

#[test]
fn it_reads_its_package_and_writes_only_its_folder() {
    let Some(b) = walls() else { return };
    std::fs::write(b.dir.join("package/hello"), "hi").unwrap();
    let (o, t) = b.sh("cat hello; echo x > $BOT_DATA/f && cat $BOT_DATA/f; (echo y > hello) 2>/dev/null || echo ro");
    assert_eq!(
        (o.end, t.as_str()),
        (End::Exit(0), "hix\nro\n"),
        "{}",
        o.log
    );
}

#[test]
fn nothing_else_of_the_user_exists_for_it() {
    let Some(b) = walls() else { return };
    let other = b.dir.join("other/private");
    let (_, t) = b.sh(&format!(
        "for f in {} /etc/shadow /proc/1/environ /proc/self/environ ~/../other/private {}; do cat $f 2>/dev/null; done; ls {} /home /root /tmp 2>/dev/null; echo end",
        other.display(),
        std::env::current_exe().unwrap().display(),
        b.dir.display(),
    ));
    assert_eq!(t, "end\n");
    let (_, t) = b.sh(&format!(
        "(echo z >> {0}) 2>/dev/null; (: > {0}) 2>/dev/null; echo end",
        other.display()
    ));
    assert_eq!(
        (
            t.as_str(),
            std::fs::read_to_string(&other).unwrap().as_str()
        ),
        ("end\n", "PRIVATE")
    );
}

#[test]
fn a_program_named_by_its_path_opens_no_folder() {
    let Some(mut b) = walls() else { return };
    let bin = b.dir.join("other/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let tool = bin.join("tool");
    // Not `cat`: where one program is all of coreutils, it goes by its name.
    std::fs::copy("/bin/sh", &tool).unwrap();
    let argv = vec![
        tool.display().to_string(),
        "-c".into(),
        "read -r x < \"$0\"; echo \"$x\"".into(),
        b.dir.join("other/private").display().to_string(),
    ];
    let start = |b: &Box_| {
        let mut text = String::new();
        run(
            &Job {
                argv: &argv,
                package: &b.dir.join("package"),
                data: &b.dir.join("data"),
                step: "check",
                trial: false,
                input: String::new(),
                secrets: &[],
                walls: b.walls.clone(),
                timeout: Some(Duration::from_secs(5)),
                output_max: 1024,
                mark: "named;",
                stop: Arc::new(AtomicBool::new(false)),
            },
            |l| text.push_str(l),
        )
        .map(|o| (text, o.log))
    };
    assert!(start(&b).unwrap_err().contains("permissions.read"));
    b.walls.read = vec![b.dir.join("other").display().to_string()];
    assert_eq!(start(&b).unwrap(), ("PRIVATE".into(), String::new()));
}

#[test]
fn its_environment_is_clean() {
    let Some(mut b) = walls() else { return };
    b.secrets = vec![("TOKEN".into(), "tok-12345".into())];
    let (o, t) =
        b.sh("env | cut -d= -f1 | sort | tr '\\n' ' '; echo; echo leak $TOKEN >&2; echo $TOKEN");
    for name in t
        .lines()
        .next()
        .unwrap()
        .split(' ')
        .filter(|n| !n.is_empty())
    {
        assert!(
            [
                "BOT_DATA",
                "BOT_STEP",
                "DECK_CONSTRUCT_RUN",
                "HOME",
                "LANG",
                "PATH",
                "PWD",
                "OLDPWD",
                "SHLVL",
                "TEMP",
                "TMP",
                "TMPDIR",
                "TOKEN",
                "USERPROFILE",
                "PYTHONDONTWRITEBYTECODE",
                "PYTHONUNBUFFERED",
                "_"
            ]
            .contains(&name),
            "{name}"
        );
    }
    assert_eq!(
        (t.lines().nth(1), o.log.as_str()),
        (Some("[TOKEN]"), "leak [TOKEN]")
    );
}

const SOCKETS: &str = "
import socket, sys
for f in ('AF_INET', 'AF_UNIX'):
    try:
        socket.socket(getattr(socket, f)).close(); print(f, 'yes')
    except OSError as e:
        print(f, 'no')
";

#[test]
fn the_network_only_when_allowed_and_never_a_local_socket() {
    let Some(mut b) = walls() else { return };
    assert_eq!(
        b.program(&["python3", "-c", SOCKETS]).1,
        "AF_INET no\nAF_UNIX no\n"
    );
    b.walls.network = true;
    assert_eq!(
        b.program(&["python3", "-c", SOCKETS]).1,
        "AF_INET yes\nAF_UNIX no\n"
    );
}

#[test]
fn it_cannot_signal_anyone_else() {
    let Some(b) = walls() else { return };
    let mut other = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let (_, t) = b.sh(&format!("kill -9 {} 2>/dev/null || echo no", other.id()));
    let alive = other.try_wait().unwrap().is_none();
    let _ = other.kill();
    let _ = other.wait();
    assert_eq!((t.as_str(), alive), ("no\n", true));
}

#[test]
fn time_output_and_memory_end() {
    let Some(mut b) = walls() else { return };
    assert_eq!(b.sh("yes").0.end, End::TooMuchOutput);
    let (o, _) = b.program(&["python3", "-c", "x = bytearray(900 * 1024 * 1024)"]);
    assert!(o.log.contains("MemoryError"), "{o:?}");
    b.timeout = 1;
    let t = Instant::now();
    assert_eq!(b.sh("sleep 30").0.end, End::Timeout);
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn nothing_of_it_is_left_even_when_a_child_slips_away() {
    let Some(b) = walls() else { return };
    // Its own session, no parent, no pipe: only the mark is left of it.
    // A time of its own: another run of these tests on the machine has such a child too.
    let time = format!("41.{}", std::process::id());
    b.sh(&format!(
        "setsid sh -c 'sleep {time}' >/dev/null 2>&1 </dev/null & sleep 0.3"
    ));
    let line = format!("sleep\0{time}\0");
    let left = || {
        std::fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .any(|e| std::fs::read(e.path().join("cmdline")).is_ok_and(|c| c == line.as_bytes()))
    };
    assert!(!left());
    sweep(&format!("{};", b.dir.display()));
}

#[test]
fn a_child_that_slips_away_and_goes_on_writing_holds_nothing_up() {
    let Some(b) = walls() else { return };
    let since = std::time::Instant::now();
    // Without the mark nobody finds it, and it writes for longer than the wait is.
    let (o, t) = b.sh("setsid env -i /bin/sh -c 'for i in 1 2 3 4 5 6 7 8 9 10 11 12 13; do echo more; /bin/sleep 2; done' & echo mine");
    assert_eq!(o.end, End::Exit(0), "{}", o.log);
    assert!(t.contains("mine"), "{t}");
    assert!(
        since.elapsed().as_secs() < 20,
        "{} s",
        since.elapsed().as_secs()
    );
}

const EMPTIES: &str = "
import os, sys
for how in (lambda p: os.close(os.open(p, os.O_RDONLY | os.O_TRUNC)), lambda p: os.truncate(p, 0), lambda p: open(p, 'w')):
    try:
        how(sys.argv[1]); print('yes')
    except OSError:
        print('no')
";

#[test]
fn the_same_walls_on_an_older_kernel() {
    for version in [1, 2, 4] {
        AT_MOST.set(version);
        let Some(b) = walls() else { return };
        let other = b.dir.join("other/private");
        let (_, t) = b.program(&["python3", "-c", EMPTIES, other.to_str().unwrap()]);
        assert_eq!(
            (t.as_str(), std::fs::metadata(&other).unwrap().len()),
            ("no\nno\nno\n", 7),
            "version {version}"
        );
        // Its own files still can be.
        let (o, t) = b.sh("echo long > $BOT_DATA/f; echo s > $BOT_DATA/f; cat $BOT_DATA/f; kill -0 1 2>/dev/null || echo no");
        assert_eq!(
            (o.end, t.as_str()),
            (End::Exit(0), "s\nno\n"),
            "version {version}: {}",
            o.log
        );
    }
}

#[test]
fn a_file_outside_cannot_be_emptied() {
    let Some(b) = walls() else { return };
    let other = b.dir.join("other/private");
    assert_eq!(
        b.program(&["python3", "-c", EMPTIES, other.to_str().unwrap()])
            .1,
        "no\nno\nno\n"
    );
}
