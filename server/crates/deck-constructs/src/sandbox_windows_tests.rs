//! The walls with real programs: Python and Node, as bots use them.

use crate::run::{has_program, run, End, Job, Outcome};
use crate::sandbox::{forget, Walls};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Box_ {
    dir: PathBuf,
    walls: Walls,
    secrets: Vec<(String, String)>,
    timeout: u64,
}

impl Drop for Box_ {
    fn drop(&mut self) {
        forget(&self.dir);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `None`: this machine has no Python, and nobody insists.
fn walls() -> Option<Box_> {
    if !has_program("python3", Path::new("")) {
        assert!(std::env::var_os("DECK_NEEDS_WALLS").is_none(), "no Python");
        return None;
    }
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "deck walls {}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    for d in ["package", "data", "other"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("other/private"), "PRIVATE").unwrap();
    Some(Box_ {
        dir,
        walls: Walls {
            network: false,
            read: vec![],
            processes: 16,
            memory_mb: 512,
        },
        secrets: vec![],
        timeout: 30,
    })
}

impl Box_ {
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
                input: r#"{"said":"hi"}"#.into(),
                secrets: &self.secrets,
                walls: self.walls.clone(),
                timeout: Some(Duration::from_secs(self.timeout)),
                output_max: 64 * 1024,
                mark: "test;",
                stop: Arc::new(AtomicBool::new(false)),
            },
            |l| {
                text.push_str(l);
                text.push('\n');
            },
        );
        (out.unwrap(), text)
    }
    fn py(&self, script: &str, args: &[&str]) -> (Outcome, String) {
        std::fs::write(self.dir.join("package/bot.py"), script).unwrap();
        self.program(&[&["python3", "bot.py"], args].concat())
    }
    fn at(&self, name: &str) -> String {
        self.dir.join(name).display().to_string()
    }
}

/// Tries each step and prints whether it went.
const TRY: &str = "
import json, os, sys, subprocess, socket
def go(name, f):
    try:
        f(); print(name, 'yes')
    except OSError:
        print(name, 'no')
";

#[test]
fn python_reads_its_package_and_writes_only_its_folder() {
    let Some(b) = walls() else { return };
    std::fs::write(b.dir.join("package/part.py"), "word = 'part'").unwrap();
    let (o, t) = b.py(
        &format!(
            "{TRY}
import part
print(json.load(sys.stdin)['said'], part.word, sys.argv[1:])
data = os.environ['BOT_DATA']
go('data', lambda: open(os.path.join(data, 'f'), 'w').write('x'))
go('again', lambda: open(os.path.join(data, 'f')).read())
go('package', lambda: open('bot.py', 'a'))
go('beside', lambda: open('new', 'w'))
"
        ),
        &["a b", r#"say "x" \"#, ""],
    );
    assert_eq!(
        (o.end, t.as_str()),
        (
            End::Exit(0),
            "hi part ['a b', 'say \"x\" \\\\', '']\ndata yes\nagain yes\npackage no\nbeside no\n"
        ),
        "{}",
        o.log
    );
}

#[test]
fn nothing_else_of_the_user_exists_for_it() {
    let Some(b) = walls() else { return };
    let home = std::env::var("USERPROFILE").unwrap();
    let probe = PathBuf::from(&home).join(format!("deck-probe-{}", std::process::id()));
    std::fs::write(&probe, "MINE").unwrap();
    let (o, t) = b.py(
        &format!(
            "{TRY}
other, probe, home, parent = sys.argv[1:]
go('other', lambda: open(other).read())
go('write', lambda: open(other, 'a'))
go('empty', lambda: os.truncate(other, 0))
go('delete', lambda: os.remove(other))
go('probe', lambda: open(probe).read())
go('home', lambda: os.listdir(home))
go('parent', lambda: os.listdir(parent))
go('kill', lambda: os.kill({}, 9))
",
            std::process::id()
        ),
        &[
            &b.at("other/private"),
            probe.to_str().unwrap(),
            &home,
            b.dir.to_str().unwrap(),
        ],
    );
    let _ = std::fs::remove_file(&probe);
    let no: String = [
        "other", "write", "empty", "delete", "probe", "home", "parent", "kill",
    ]
    .iter()
    .map(|n| format!("{n} no\n"))
    .collect();
    assert_eq!((o.end, t), (End::Exit(0), no), "{}", o.log);
    assert_eq!(
        std::fs::read_to_string(b.dir.join("other/private")).unwrap(),
        "PRIVATE"
    );
}

#[test]
fn a_right_to_read_holds_only_while_it_is_given() {
    let Some(mut b) = walls() else { return };
    let script = format!("{TRY}\ngo('read', lambda: open(sys.argv[1]).read())\ngo('write', lambda: open(sys.argv[1], 'a'))");
    let file = b.at("other/private");
    b.walls.read = vec![b.at("other")];
    assert_eq!(b.py(&script, &[&file]).1, "read yes\nwrite no\n");
    b.walls.read = vec![];
    assert_eq!(b.py(&script, &[&file]).1, "read no\nwrite no\n");
}

#[test]
fn one_bot_does_not_see_the_other() {
    let (Some(a), Some(b)) = (walls(), walls()) else {
        return;
    };
    let (o, _) = a.py(
        "import os; open(os.path.join(os.environ['BOT_DATA'], 'mine'), 'w').write('A')",
        &[],
    );
    assert_eq!(o.end, End::Exit(0), "{}", o.log);
    let (_, t) = b.py(
        &format!("{TRY}\ngo('data', lambda: open(sys.argv[1]).read())\ngo('package', lambda: open(sys.argv[2]).read())"),
        &[&a.at("data/mine"), &a.at("package/bot.py")],
    );
    assert_eq!(t, "data no\npackage no\n");
}

#[test]
fn a_program_of_the_package_opens_nothing_to_other_bots() {
    let (Some(a), Some(b)) = (walls(), walls()) else {
        return;
    };
    // Any program that needs nothing next to it.
    let system = std::env::var("SystemRoot").unwrap();
    for folder in ["package", "other"] {
        let to = a.dir.join(folder).join("tool.exe");
        std::fs::copy(format!(r"{system}\System32\whoami.exe"), to).unwrap();
    }
    std::fs::write(a.dir.join("package/part"), "A").unwrap();
    let argv = |name: &str| vec![a.dir.join(name).display().to_string()];
    let (o, _) = a.program(&[&argv("package/tool.exe")[0]]);
    assert_ne!(o.end, End::Timeout);
    // Outside the package and the PATH: refused, and its folder stays closed.
    let refused = run(
        &Job {
            argv: &argv("other/tool.exe"),
            package: &b.dir.join("package"),
            data: &b.dir.join("data"),
            step: "check",
            trial: false,
            input: String::new(),
            secrets: &[],
            walls: b.walls.clone(),
            timeout: Some(Duration::from_secs(5)),
            output_max: 1024,
            mark: "test;",
            stop: Arc::new(AtomicBool::new(false)),
        },
        |_| {},
    );
    assert!(refused.unwrap_err().contains("permissions.read"));
    let (_, t) = b.py(
        &format!("{TRY}\ngo('part', lambda: open(sys.argv[1]).read())\ngo('other', lambda: open(sys.argv[2]).read())"),
        &[&a.at("package/part"), &a.at("other/private")],
    );
    assert_eq!(t, "part no\nother no\n");
}

#[test]
fn its_environment_is_clean() {
    let Some(mut b) = walls() else { return };
    b.secrets = vec![("TOKEN".into(), "tok-12345".into())];
    let (o, t) = b.py("import os, sys
print(*sorted(os.environ))
print('leak', os.environ['TOKEN'], file=sys.stderr); print(os.environ['TOKEN'], os.path.expanduser('~') == os.environ['BOT_DATA'])", &[]);
    let mut lines = t.lines();
    for name in lines.next().unwrap().split(' ') {
        assert!(
            crate::run::RESERVED_ENV.contains(&name)
                || name == "TOKEN"
                || name.starts_with("PYTHON"),
            "{name}"
        );
    }
    assert_eq!(
        (lines.next(), o.log.as_str()),
        (Some("[TOKEN] True"), "leak [TOKEN]")
    );
}

#[test]
fn the_network_only_when_allowed_and_never_this_machine() {
    let Some(mut b) = walls() else { return };
    let own = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = own.local_addr().unwrap().port().to_string();
    let script = format!(
        "{TRY}
import urllib.request
go('local', lambda: socket.create_connection(('127.0.0.1', int(sys.argv[1])), 3))
go('web', lambda: urllib.request.urlopen('https://github.com', timeout=20).read(10))
"
    );
    assert_eq!(b.py(&script, &[&port]).1, "local no\nweb no\n");
    // A computer without a network cannot show the rest.
    if std::env::var_os("DECK_NEEDS_WALLS").is_some() {
        b.walls.network = true;
        let (o, t) = b.py(&script, &[&port]);
        assert_eq!(t, "local no\nweb yes\n", "{}", o.log);
    }
}

#[test]
fn node_runs_too() {
    let Some(b) = walls() else { return };
    if !has_program("node", Path::new("")) {
        return;
    }
    std::fs::write(b.dir.join("package/part.js"), "exports.word = 'part'").unwrap();
    std::fs::write(
        b.dir.join("package/bot.js"),
        "
const fs = require('fs'), path = require('path');
const go = (n, f) => { try { f(); console.log(n, 'yes'); } catch { console.log(n, 'no'); } };
console.log(JSON.parse(fs.readFileSync(0, 'utf8')).said, require('./part').word);
go('data', () => fs.writeFileSync(path.join(process.env.BOT_DATA, 'f'), 'x'));
go('other', () => fs.readFileSync(process.argv[2]));
",
    )
    .unwrap();
    let (o, t) = b.program(&["node", "bot.js", &b.at("other/private")]);
    assert_eq!(
        (o.end, t.as_str()),
        (End::Exit(0), "hi part\ndata yes\nother no\n"),
        "{}",
        o.log
    );
}

#[test]
fn time_output_memory_and_processes_end() {
    let Some(mut b) = walls() else { return };
    assert_eq!(
        b.py("while True: print('y' * 1000)", &[]).0.end,
        End::TooMuchOutput
    );
    let (o, _) = b.py("x = bytearray(900 * 1024 * 1024)", &[]);
    assert!(o.log.contains("MemoryError"), "{o:?}");
    let many = format!("{TRY}
kids = []
for i in range(30): go('start', lambda: kids.append(subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(20)'])))
");
    let (_, t) = b.py(&many, &[]);
    let started = t.matches("yes").count();
    assert!((1..16).contains(&started), "{t}");
    b.timeout = 1;
    let t = Instant::now();
    assert_eq!(b.py("import time; time.sleep(30)", &[]).0.end, End::Timeout);
    assert!(t.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_child_has_the_same_walls_and_does_not_outlive_it() {
    let Some(b) = walls() else { return };
    // The child writes on and on; it is told to go its own way.
    let (o, t) = b.py(
        &format!(
            "{TRY}
child = '''
import os, sys, time
try: open(sys.argv[1]).read(); print('child yes', flush=True)
except OSError: print('child no', flush=True)
while True:
    open(os.path.join(os.environ['BOT_DATA'], 'beat'), 'w').write(str(time.time())); time.sleep(.05)
'''
p = subprocess.Popen([sys.executable, '-c', child, sys.argv[1]], stdout=subprocess.PIPE, text=True, creationflags=0x8 | 0x200)
print(p.stdout.readline().strip())
go('away', lambda: subprocess.Popen([sys.executable, '-c', 'pass'], creationflags=0x01000000))
"
        ),
        &[&b.at("other/private")],
    );
    assert_eq!(
        (o.end, t.as_str()),
        (End::Exit(0), "child no\naway no\n"),
        "{}",
        o.log
    );
    let beat = || {
        let mut s = String::new();
        std::fs::File::open(b.dir.join("data/beat"))
            .and_then(|mut f| f.read_to_string(&mut s))
            .unwrap();
        s
    };
    std::thread::sleep(Duration::from_millis(300));
    let was = beat();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(beat(), was, "it still runs");
}
