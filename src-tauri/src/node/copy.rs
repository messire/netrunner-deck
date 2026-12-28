//! What Deck keeps of a node on disk (docs/adr/0017-node-sync.md, "Deck's own
//! copy"), a folder per server entry under `nodes/` in Deck's data:
//!
//! * `state.json`: the state as it was when log `g` began;
//! * `log-<g>.jsonl`: the lines of the stream since, each written whole before
//!   it is shown, so reading the copy is folding the same lines again;
//! * `told.json` (`told.rs`), which outlives the two;
//! * `lock`: held by the one Deck that writes here.
//!
//! What does not fit is thrown away: the server has it all.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::fold::{text, Fold};

const SCHEMA: u64 = 1;
/// A log this long is folded into a new `state.json`.
const COMPACT_AT: u64 = 1024 * 1024;
/// All copies together.
const MOST_BYTES: u64 = 64 * 1024 * 1024;
/// A server that was not there for so long is forgotten.
const MOST_AGE: Duration = Duration::from_secs(90 * 24 * 3600);
const STATE: &str = "state.json";
const LOCK: &str = "lock";

/// Slash commands and models by the hash of their content.
pub type Directories = BTreeMap<String, Value>;

pub fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The folder of the server at `address`. Its name is a hash (FNV-1a, 128
/// bits): an address has characters and a length no file name may have.
pub fn folder(root: &Path, address: &str) -> PathBuf {
    let hash = address
        .bytes()
        .fold(0x6c62272e07bb014262b821756295c58d_u128, |hash, byte| {
            (hash ^ u128::from(byte)).wrapping_mul(0x0000000001000000000000000000013b)
        });
    root.join(format!("{hash:032x}"))
}

/// Whole or not at all, also when the machine stops meanwhile.
pub fn replace(path: &Path, content: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

/// Its owner is the only Deck that writes in the folder.
pub struct Lock(#[allow(dead_code)] File);

impl Lock {
    /// `None`: another Deck has it, or nothing can be written there.
    pub fn take(dir: &Path) -> Option<Lock> {
        lock_file(&dir.join(LOCK)).map(Lock)
    }
}

/// An exclusive lock of `path`, for as long as the file is open. `None`:
/// another Deck has it, or (that is logged) it cannot be had at all.
pub fn lock_file(path: &Path) -> Option<File> {
    let open = || {
        fs::create_dir_all(path.parent().unwrap_or(Path::new("")))?;
        // (Windows locks no file that was opened only to append.)
        let mut options = OpenOptions::new();
        let file = options.create(true).write(true).truncate(false);
        let file = file.open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err),
        }
    };
    open().unwrap_or_else(|err: io::Error| {
        tracing::warn!(path = %path.display(), %err, "no lock: nothing is kept there");
        None
    })
}

/// What was read back.
#[derive(Default)]
pub struct Kept {
    pub fold: Fold,
    pub dirs: Directories,
    /// When the server said the last of it (unix ms).
    pub at_ms: Option<u64>,
}

/// The open copy; [`Lock`] says that it is ours.
pub struct Copy {
    dir: PathBuf,
    address: String,
    generation: u64,
    log: File,
    bytes: u64,
}

fn log_path(dir: &Path, generation: u64) -> PathBuf {
    dir.join(format!("log-{generation}.jsonl"))
}

fn is_log(name: &str) -> bool {
    name.starts_with("log-") && name.ends_with(".jsonl")
}

/// The files of the copy, without what outlives it.
fn files(dir: &Path) -> Vec<PathBuf> {
    let names = fs::read_dir(dir).into_iter().flatten().flatten();
    names
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            is_log(&name) || name == STATE || name == "state.tmp"
        })
        .map(|e| e.path())
        .collect()
}

/// Drops the copy in `dir`; what outlives it stays.
pub fn remove_files(dir: &Path) {
    for path in files(dir) {
        if let Err(err) = fs::remove_file(&path) {
            tracing::warn!(%err, "an old copy of a node could not be removed");
        }
    }
}

impl Copy {
    /// The copy in `dir` and what it says; an empty one when there is none
    /// that fits.
    pub fn open(dir: &Path, address: &str) -> io::Result<(Copy, Kept)> {
        let (generation, kept) = match read(dir, address) {
            Ok(Some(found)) => found,
            Ok(None) => (0, Kept::default()),
            Err(why) => {
                tracing::warn!(why, "the copy of a node does not fit; it is taken anew");
                remove_files(dir);
                (0, Kept::default())
            }
        };
        let current = log_path(dir, generation);
        for path in files(dir) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if is_log(&name) && path != current {
                let _ = fs::remove_file(&path);
            }
        }
        let log = OpenOptions::new().create(true).append(true).open(current)?;
        let bytes = log.metadata()?.len();
        let mut copy = Copy {
            dir: dir.into(),
            address: address.into(),
            generation,
            log,
            bytes,
        };
        if generation == 0 && bytes == 0 {
            copy.append(&json!({ "schema": SCHEMA, "address": address }))?;
        }
        Ok((copy, kept))
    }

    /// Keep a line of the stream, before anybody sees what it says.
    pub fn line(&mut self, line: &Value) -> io::Result<()> {
        let mut line = without_inputs(line);
        if text(&line, "event") == Some("deck.node.live") {
            line["at"] = json!(now_ms());
        }
        self.append(&line)
    }

    pub fn directory(&mut self, dir: &Value) -> io::Result<()> {
        self.append(&json!({ "dir": dir }))
    }

    fn append(&mut self, line: &Value) -> io::Result<()> {
        // In one piece: half a line is only left by a machine that stopped.
        let line = format!("{line}\n");
        self.log.write_all(line.as_bytes())?;
        self.bytes += line.len() as u64;
        Ok(())
    }

    pub fn is_long(&self) -> bool {
        self.bytes > COMPACT_AT
    }

    /// Begin a new log over `fold`, which has all lines of this one. The old
    /// log cannot be read over the new state: its number is another.
    pub fn compact(&mut self, fold: &Fold, dirs: &Directories) -> io::Result<()> {
        let used = fold.directories();
        let dirs: BTreeMap<&String, &Value> = dirs
            .iter()
            .filter(|(hash, _)| used.contains(*hash))
            .collect();
        let generation = self.generation + 1;
        let mut state = fold.save();
        state.insert("schema".into(), json!(SCHEMA));
        state.insert("address".into(), json!(self.address));
        state.insert("generation".into(), json!(generation));
        state.insert("at".into(), json!(now_ms()));
        state.insert("directories".into(), json!(dirs));
        let mut state = Value::from(state);
        for record in state["records"].as_array_mut().into_iter().flatten() {
            strip(record);
        }
        let state = state.to_string();
        if state.len() as u64 > MOST_BYTES {
            return Err(io::Error::other("the node is too large to be kept"));
        }
        replace(&self.dir.join(STATE), state.as_bytes())?;
        let old = log_path(&self.dir, self.generation);
        self.log = File::create(log_path(&self.dir, generation))?;
        self.generation = generation;
        self.bytes = 0;
        // What comes next belongs to the connection that is open now.
        self.append(&fold.head())?;
        let _ = fs::remove_file(old);
        Ok(())
    }
}

/// Generation and content of the copy; `None`: there is none.
fn read(dir: &Path, address: &str) -> Result<Option<(u64, Kept)>, &'static str> {
    let mut kept = Kept::default();
    let mut generation = 0;
    let state = dir.join(STATE);
    if state.exists() {
        let bytes = fs::read(state).map_err(|_| "state.json cannot be read")?;
        let state: Value = serde_json::from_slice(&bytes).map_err(|_| "state.json is broken")?;
        if state["schema"] != SCHEMA || state["address"] != address {
            return Err("another schema or address");
        }
        generation = state["generation"].as_u64().ok_or("no generation")?;
        kept.fold = Fold::load(&state).ok_or("a record is broken")?;
        kept.at_ms = state["at"].as_u64();
        for (hash, dir) in state["directories"].as_object().into_iter().flatten() {
            kept.dirs.insert(hash.clone(), dir.clone());
        }
    }
    let path = log_path(dir, generation);
    let log = match fs::read(&path) {
        Ok(log) => log,
        // Compaction ended before the new log began.
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok((generation > 0).then_some((generation, kept)));
        }
        Err(_) => return Err("the log cannot be read"),
    };
    let whole = log.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
    if whole < log.len() {
        let file = OpenOptions::new().write(true).open(&path);
        file.and_then(|f| f.set_len(whole as u64))
            .map_err(|_| "the torn end of the log cannot be cut")?;
    }
    let lines = log[..whole]
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty());
    for (n, line) in lines.enumerate() {
        let line: Value =
            serde_json::from_slice(line).map_err(|_| "a line of the log is broken")?;
        if n == 0 && generation == 0 {
            // No `state.json` yet, which would say it.
            if line["schema"] != SCHEMA || line["address"] != address {
                return Err("another schema or address");
            }
            continue;
        }
        if let Some(dir) = line.get("dir") {
            let hash = text(dir, "hash").ok_or("a directory has no hash")?;
            kept.dirs.insert(hash.into(), dir.clone());
            continue;
        }
        kept.fold.line(&line).map_err(|unfit| unfit.0)?;
        kept.at_ms = line["at"].as_u64().or(kept.at_ms);
    }
    kept.fold.unlink();
    kept.fold.take_opened();
    Ok(Some((generation, kept)))
}

/// An open request is kept as `more: true`: what it asks for is not for the
/// disk, and it cannot be answered before the server says again that it is open.
fn strip(record: &mut Value) {
    for ask in record["set"]["asks"].as_array_mut().into_iter().flatten() {
        if let Some(ask) = ask.as_object_mut() {
            ask.remove("input");
            ask.remove("suggestions");
            ask.insert("more".into(), json!(true));
        }
    }
}

fn without_inputs(line: &Value) -> Value {
    let mut line = line.clone();
    if let Some(items) = line
        .pointer_mut("/data/items")
        .and_then(Value::as_array_mut)
    {
        for item in items {
            if item.pointer("/set/asks").is_some() {
                strip(item);
            }
        }
    }
    line
}

/// Forget the server at `address` altogether.
pub fn forget(root: &Path, address: &str) {
    match fs::remove_dir_all(folder(root, address)) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            tracing::warn!(%err, "the copy of a removed server is still there");
        }
        _ => {}
    }
}

/// Removes what was not used for long, then the oldest copies beyond what all
/// may take. `mine` and the folders another Deck holds stay.
pub fn tidy(root: &Path, mine: &BTreeSet<PathBuf>) {
    tidy_to(root, mine, MOST_BYTES, SystemTime::now());
}

fn tidy_to(root: &Path, mine: &BTreeSet<PathBuf>, most: u64, now: SystemTime) {
    let mut copies: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let found = fs::read_dir(&dir).into_iter().flatten().flatten();
        let metas: Vec<fs::Metadata> = found.filter_map(|e| e.metadata().ok()).collect();
        let used = metas.iter().filter_map(|m| m.modified().ok()).max();
        let bytes = metas.iter().map(fs::Metadata::len).sum();
        copies.push((used.unwrap_or(UNIX_EPOCH), bytes, dir));
    }
    copies.sort();
    let mut total: u64 = copies.iter().map(|(_, bytes, _)| bytes).sum();
    for (used, bytes, dir) in copies {
        let old = now.duration_since(used).is_ok_and(|age| age > MOST_AGE);
        if mine.contains(&dir) || !(old || total > most) {
            continue;
        }
        let Some(lock) = Lock::take(&dir) else {
            continue;
        };
        if old {
            // (A locked file cannot be removed on every system.)
            drop(lock);
            let _ = fs::remove_dir_all(&dir);
        } else {
            remove_files(&dir);
        }
        total = total.saturating_sub(bytes);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::fold::tests::{case, check, lines};
    use super::*;

    /// A folder of its own, gone with the test.
    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn new(name: &str) -> Temp {
            let name = format!("deck-node-{name}-{}-{}", std::process::id(), now_ms());
            let dir = std::env::temp_dir().join(name);
            fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const AT: &str = "dev@box.example.com:/run/a.sock";

    fn write(dir: &Path, case: &str) -> Value {
        let case = super::tests::case(case);
        let (mut copy, _) = Copy::open(dir, AT).unwrap();
        for line in lines(&case) {
            copy.line(&line).unwrap();
        }
        case
    }

    fn reopen(dir: &Path) -> Kept {
        Copy::open(dir, AT).unwrap().1
    }

    #[test]
    fn what_was_received_is_there_again_but_not_live_and_without_inputs() {
        let temp = Temp::new("again");
        let case = write(&temp.0, "a first snapshot");
        let kept = reopen(&temp.0);
        let mut expect = case["expect"].clone();
        expect["live"] = json!(false);
        expect["answerable"] = json!([]);
        check("copy", &kept.fold, &expect);
        assert!(kept.at_ms.is_some());
        let log = fs::read_to_string(log_path(&temp.0, 0)).unwrap();
        assert!(!log.contains("echo hi"));
        let params = kept.fold.params();
        assert_eq!(
            (&params["epoch"], &params["cursor"]),
            (&json!("e1"), &json!(8))
        );
    }

    /// Deck ended between receiving a batch and storing it: the cursor is the
    /// old one, so the server sends it again.
    #[test]
    fn a_line_that_was_not_stored_was_not_received() {
        let temp = Temp::new("lost");
        write(&temp.0, "a first snapshot");
        let path = log_path(&temp.0, 0);
        let log = fs::read(&path).unwrap();
        for cut in [1, 5, 20] {
            fs::write(&path, &log[..log.len() - cut]).unwrap();
            let kept = reopen(&temp.0);
            assert_eq!(
                kept.fold.params()["epoch"],
                Value::Null,
                "live was torn off"
            );
            assert_eq!(kept.fold.agents().count(), 2);
            assert!(fs::read(&path).unwrap().ends_with(b"\n"));
        }
    }

    #[test]
    fn a_broken_line_a_schema_or_an_address_drops_the_copy_but_not_what_was_told() {
        let temp = Temp::new("broken");
        for damage in 0..3 {
            write(&temp.0, "a first snapshot");
            fs::write(temp.0.join("told.json"), "{}").unwrap();
            let (mut copy, kept) = Copy::open(&temp.0, AT).unwrap();
            copy.compact(&kept.fold, &kept.dirs).unwrap();
            drop(copy);
            assert!(!reopen(&temp.0).fold.is_empty());
            let state = temp.0.join(STATE);
            let text = fs::read_to_string(&state).unwrap();
            match damage {
                0 => fs::write(log_path(&temp.0, 1), "not json\n").unwrap(),
                1 => fs::write(&state, text.replace("\"schema\":1", "\"schema\":2")).unwrap(),
                _ => fs::write(&state, text.replace("/run/a.sock", "/run/b.sock")).unwrap(),
            }
            assert!(reopen(&temp.0).fold.is_empty(), "{damage}");
            assert!(!state.exists());
            assert!(temp.0.join("told.json").exists());
        }
    }

    /// Every point at which a compaction may end.
    #[test]
    fn compaction_can_stop_anywhere() {
        let temp = Temp::new("compact");
        let case = write(&temp.0, "a first snapshot");
        let mut expect = case["expect"].clone();
        expect["live"] = json!(false);
        expect["answerable"] = json!([]);
        let old = fs::read(log_path(&temp.0, 0)).unwrap();

        // Before the rename: the new state is not there yet.
        fs::write(temp.0.join("state.tmp"), "{\"schema\":1,").unwrap();
        check("before", &reopen(&temp.0).fold, &expect);

        let (mut copy, mut kept) = Copy::open(&temp.0, AT).unwrap();
        let dir = json!({ "hash": "beef", "kind": "models", "items": [] });
        kept.dirs.insert("beef".into(), dir.clone());
        kept.dirs.insert("0000".into(), json!({ "hash": "0000" }));
        copy.compact(&kept.fold, &kept.dirs).unwrap();
        drop(copy);
        let after = reopen(&temp.0);
        check("after", &after.fold, &expect);
        assert_eq!(after.dirs, BTreeMap::from([("beef".to_string(), dir)]));

        // After the rename: the old log is still there, the new one not.
        fs::remove_file(log_path(&temp.0, 1)).unwrap();
        fs::write(log_path(&temp.0, 0), old).unwrap();
        check("between", &reopen(&temp.0).fold, &expect);
        assert!(!log_path(&temp.0, 0).exists());
    }

    #[test]
    fn lines_after_a_compaction_go_on_with_the_open_connection() {
        let temp = Temp::new("goes-on");
        let (mut copy, mut kept) = Copy::open(&temp.0, AT).unwrap();
        let first = case("a first snapshot");
        for line in lines(&first) {
            copy.line(&line).unwrap();
            kept.fold.line(&line).unwrap();
        }
        assert!(kept.fold.settled());
        copy.compact(&kept.fold, &kept.dirs).unwrap();
        let gone = json!({ "event": "deck.node.batch", "data": { "to": 9, "items": [
            { "rev": 9, "kind": "agent", "id": "w1:p2", "gone": true } ] } });
        copy.line(&gone).unwrap();
        drop(copy);
        let kept = reopen(&temp.0);
        assert_eq!(kept.fold.agents().count(), 1);
        assert_eq!(kept.fold.params()["cursor"], 9);
    }

    #[test]
    fn one_deck_owns_a_copy() {
        let temp = Temp::new("lock");
        let first = Lock::take(&temp.0);
        assert!(first.is_some() && Lock::take(&temp.0).is_none());
        drop(first);
        assert!(Lock::take(&temp.0).is_some());
    }

    #[test]
    fn old_and_too_many_copies_go() {
        let temp = Temp::new("tidy");
        let dirs: Vec<PathBuf> = (0..3).map(|n| temp.0.join(n.to_string())).collect();
        for dir in &dirs {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(STATE), "x".repeat(1000)).unwrap();
            fs::write(dir.join("told.json"), "{}").unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        let mine = BTreeSet::from([dirs[0].clone()]);
        tidy_to(&temp.0, &mine, 2500, SystemTime::now());
        let has = |n: usize| dirs[n].join(STATE).exists();
        assert!(has(0) && !has(1) && has(2));
        assert!(dirs[1].join("told.json").exists());
        tidy_to(&temp.0, &mine, 2500, SystemTime::now() + MOST_AGE * 2);
        assert!(has(0) && !dirs[1].exists() && !dirs[2].exists());
    }

    #[test]
    fn a_folder_is_for_the_whole_address() {
        let root = Path::new("nodes");
        let all: BTreeSet<PathBuf> = [
            AT,
            "ops@box.example.com:/run/a.sock",
            "dev@box.example.com:/run/A.sock",
        ]
        .iter()
        .map(|a| folder(root, a))
        .collect();
        assert_eq!(all.len(), 3);
    }
}
