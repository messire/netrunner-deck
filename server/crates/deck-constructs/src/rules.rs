//! Which instruction files a session in a folder reads by itself today: those
//! a harness of its own has to name, and those it cannot (#229).

use std::path::{Path, PathBuf};

/// Imports follow imports; so deep Claude Code goes itself.
const DEEP: usize = 5;
const MANY: usize = 200;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Found {
    /// Inside the folder, by their path in it, with their size.
    pub inside: Vec<(String, u64)>,
    /// Read too, but above the folder or elsewhere.
    pub outside: Vec<String>,
}

impl Found {
    fn add(&mut self, folder: &Path, path: &Path, deep: usize) {
        let Ok(real) = std::fs::canonicalize(path) else {
            return;
        };
        if !real.is_file() || self.inside.len() + self.outside.len() >= MANY {
            return;
        }
        let text = std::fs::read_to_string(&real).unwrap_or_default();
        match real.strip_prefix(folder) {
            Ok(own) => {
                let own = own.to_string_lossy().replace('\\', "/");
                if self.inside.iter().any(|(p, _)| *p == own) {
                    return;
                }
                self.inside.push((own, text.len() as u64));
            }
            Err(_) => {
                let name = real.display().to_string();
                if self.outside.contains(&name) {
                    return;
                }
                self.outside.push(name);
            }
        }
        if deep == 0 {
            return;
        }
        let beside = real.parent().unwrap_or(folder).to_path_buf();
        for one in imports(&text) {
            self.add(folder, &beside.join(one), deep - 1);
        }
    }

    fn rules(&mut self, folder: &Path, dir: &Path, deep: usize) {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        all.sort();
        for path in all {
            // A linked folder may lead into any tree: it is not walked.
            if path.is_dir() && !path.is_symlink() && deep > 0 {
                self.rules(folder, &path, deep - 1);
            } else if path.extension().is_some_and(|e| e == "md") {
                self.add(folder, &path, DEEP);
            }
        }
    }
}

/// `@docs/rules.md` in its text; what names no file is dropped later.
fn imports(text: &str) -> Vec<PathBuf> {
    let words = text.split_whitespace().filter_map(|w| w.strip_prefix('@'));
    let clean = words.map(|w| w.trim_end_matches(['.', ',', ';', ':', ')']));
    clean
        .filter(|w| !w.is_empty())
        .map(|w| match (w.strip_prefix("~/"), std::env::var_os("HOME")) {
            (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
            _ => PathBuf::from(w),
        })
        .collect()
}

pub(crate) fn found(folder: &Path) -> Found {
    let mut out = Found::default();
    let Ok(folder) = std::fs::canonicalize(folder) else {
        return out;
    };
    let its = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"];
    // `.claude/CLAUDE.md` of the home folder is the user's, for all projects.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for dir in folder.ancestors() {
        let users = dir != folder && home.as_deref() == Some(dir);
        for name in its {
            if !(users && name.starts_with(".claude/")) {
                out.add(&folder, &dir.join(name), DEEP);
            }
        }
    }
    out.rules(&folder, &folder.join(".claude/rules"), DEEP);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_session_reads_by_itself_is_found_and_told_apart() {
        let top = std::env::temp_dir().join(format!("deck-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let app = top.join("app");
        for (path, text) in [
            ("CLAUDE.md", "above"),
            ("shared.md", "for all"),
            (
                "app/CLAUDE.md",
                "See @docs/release.md, mail a@b.c and @nobody. Also @../shared.md",
            ),
            ("app/CLAUDE.local.md", "mine"),
            ("app/docs/release.md", "never on Friday"),
            ("app/.claude/rules/a.md", "a"),
            ("app/.claude/rules/deep/b.md", "b"),
            ("app/.claude/rules/c.txt", "c"),
        ] {
            let path = top.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let f = found(&app);
        let inside: Vec<&str> = f.inside.iter().map(|(p, _)| p.as_str()).collect();
        let all = [
            "CLAUDE.md",
            "docs/release.md",
            "CLAUDE.local.md",
            ".claude/rules/a.md",
            ".claude/rules/deep/b.md",
        ];
        assert_eq!(inside, all);
        let real = std::fs::canonicalize(&top).unwrap();
        let outside = ["shared.md", "CLAUDE.md"].map(|p| real.join(p).display().to_string());
        assert_eq!(f.outside, outside);
        let _ = std::fs::remove_dir_all(&top);
    }
}
