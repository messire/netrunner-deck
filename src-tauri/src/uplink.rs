//! UPLINK on Deck's side: the log of what each pull brought in, kept in
//! Deck's `uplink.json`, each entry tagged with its server. The git work
//! itself (`deck.uplink.*`) runs on the server's machine
//! (`deck_accounts::uplink`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

pub use deck_accounts::uplink::{Sync, Update};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Saved {
    #[serde(default)]
    pub updates: Vec<Update>,
    /// `server|path|to` of entries the user removed, so a reflog scan does not bring them back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dismissed: Vec<String>,
}

/// One pull's identity: the same checkout reaching the same commit.
fn key_of(u: &Update) -> String {
    format!(
        "{}|{}|{}",
        u.server.as_deref().unwrap_or(""),
        u.path.to_lowercase(),
        u.to
    )
}

pub struct Store {
    path: PathBuf,
    saved: Mutex<Saved>,
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join("uplink.json");
        let saved = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            saved: Mutex::new(saved),
        }
    }
    pub fn get(&self) -> Saved {
        self.saved.lock().map(|s| s.clone()).unwrap_or_default()
    }
    fn edit(&self, f: impl FnOnce(&mut Saved)) -> Result<Saved, String> {
        let mut g = self
            .saved
            .lock()
            .map_err(|_| "uplink poisoned".to_string())?;
        f(&mut g);
        // newest first, bounded
        g.updates.sort_by_key(|u| std::cmp::Reverse(u.at_ms));
        g.updates.truncate(300);
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(&*g).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())?;
        Ok(g.clone())
    }
    pub fn push(&self, u: Update) -> Result<Saved, String> {
        self.edit(|s| s.updates.insert(0, u))
    }
    pub fn mark_seen(&self) -> Result<Saved, String> {
        self.edit(|s| s.updates.iter_mut().for_each(|u| u.seen = true))
    }
    pub fn remove(&self, id: &str) -> Result<Saved, String> {
        self.edit(|s| {
            let gone: Vec<String> = s
                .updates
                .iter()
                .filter(|u| u.id == id)
                .map(key_of)
                .collect();
            s.updates.retain(|u| u.id != id);
            s.dismissed.extend(gone);
            let n = s.dismissed.len();
            if n > 600 {
                s.dismissed.drain(..n - 600);
            }
        })
    }
    /// Pulls found in the checkouts' reflogs: the ones not logged yet (nor
    /// removed by the user) are added, unseen. `None` when nothing was new.
    pub fn merge_found(&self, found: Vec<Update>) -> Result<Option<Saved>, String> {
        let have = |s: &Saved, u: &Update| {
            let k = key_of(u);
            s.updates.iter().any(|x| key_of(x) == k) || s.dismissed.contains(&k)
        };
        let fresh: Vec<Update> = {
            let g = self
                .saved
                .lock()
                .map_err(|_| "uplink poisoned".to_string())?;
            found.into_iter().filter(|u| !have(&g, u)).collect()
        };
        if fresh.is_empty() {
            return Ok(None);
        }
        self.edit(|s| {
            for u in fresh {
                if !have(s, &u) {
                    s.updates.push(u);
                }
            }
        })
        .map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upd(id: &str, path: &str, to: &str, at: u64) -> Update {
        Update {
            id: id.into(),
            repo: "r".into(),
            path: path.into(),
            branch: "main".into(),
            from: "a".into(),
            to: to.into(),
            at_ms: at,
            commits: vec![],
            seen: false,
            server: Some("s1".into()),
        }
    }

    #[test]
    fn found_pulls_merge_once_and_removed_ones_stay_gone() {
        let dir = std::env::temp_dir().join(format!("uplink-test-{}", std::process::id()));
        let st = Store::open(&dir);
        st.push(upd("deck", "C:/w/r", "bbb", 10)).unwrap();
        // The pull Deck already logged, seen again in the reflog (other id, other case): skipped.
        let added = st
            .merge_found(vec![
                upd("u1", "c:/w/r", "bbb", 10),
                upd("u2", "C:/w/r", "ccc", 20),
            ])
            .unwrap()
            .unwrap();
        assert_eq!(
            added
                .updates
                .iter()
                .map(|u| u.to.as_str())
                .collect::<Vec<_>>(),
            ["ccc", "bbb"]
        );
        assert!(st
            .merge_found(vec![upd("u2", "C:/w/r", "ccc", 20)])
            .unwrap()
            .is_none());
        st.remove("u2").unwrap();
        assert!(st
            .merge_found(vec![upd("u2", "C:/w/r", "ccc", 20)])
            .unwrap()
            .is_none());
        assert_eq!(st.get().updates.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
