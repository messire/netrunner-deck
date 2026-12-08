//! Artifacts of a task (OR-03, ADR 0009): files the task refers to by
//! path, size and hash instead of carrying their content.
//!
//! An artifact stays where it is, inside one allowed root (the task's
//! workspace folder). Registering one checks that its path stays inside
//! the root (no `..`, no absolute path, no link leading out), that it is a
//! regular file within the size limit, and that it carries nothing that
//! looks like a secret; it records its SHA-256. Reading it checks all of
//! that again plus the hash: a changed or missing file is reported as
//! such, never served as the registered one. Reads are bounded slices.
//!
//! This is a check on paths Deck opens, not isolation: the agent itself
//! runs with whatever access the user gave it.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Largest file that can be registered.
pub const MAX_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;
/// Largest slice one read returns.
pub const MAX_READ_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// `a-` and the first 12 hex digits of the hash and path.
    pub id: String,
    pub task: String,
    pub workspace: String,
    /// Relative to the workspace, with `/` separators.
    pub path: String,
    pub sha256: String,
    pub size: u64,
    /// Who registered it (`user`, `agent:<turn>`, …).
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ArtifactError {
    /// The path leaves the allowed root (`..`, absolute, or a link).
    Outside(String),
    Missing(String),
    NotAFile(String),
    TooLarge {
        size: u64,
        max: u64,
    },
    /// The content matches a secret pattern; nothing was recorded.
    Secret(String),
    /// The file changed since it was registered.
    Stale {
        expected: String,
        found: String,
    },
    Io(String),
}

impl std::fmt::Display for ArtifactError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArtifactError::Outside(p) => write!(f, "{p} is outside the task's workspace"),
            ArtifactError::Missing(p) => write!(f, "{p} does not exist"),
            ArtifactError::NotAFile(p) => write!(f, "{p} is not a regular file"),
            ArtifactError::TooLarge { size, max } => {
                write!(f, "the file has {size} bytes, more than {max}")
            }
            ArtifactError::Secret(what) => {
                write!(f, "the content looks like it holds a secret ({what})")
            }
            ArtifactError::Stale { expected, found } => write!(
                f,
                "the file changed since it was registered (sha256 {} → {})",
                &expected[..12.min(expected.len())],
                &found[..12.min(found.len())]
            ),
            ArtifactError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ArtifactError {}

/// A bounded part of an artifact's content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slice {
    pub offset: u64,
    pub text: String,
    /// Bytes after this slice.
    pub remaining: u64,
}

/// The same rule on every platform: a path written for Windows (a drive, a
/// leading separator, a `..` between backslashes) is outside on Unix too,
/// where a backslash is an ordinary character.
pub(crate) fn written_outside(rel: &str) -> bool {
    let b = rel.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
        || rel.starts_with(['/', '\\'])
        || rel.split(['/', '\\']).any(|s| s == "..")
}

/// Resolves `rel` inside `root`, refusing anything that ends up outside
/// it once links are followed.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, ArtifactError> {
    let outside = || ArtifactError::Outside(rel.to_string());
    let candidate = Path::new(rel);
    if written_outside(rel) {
        return Err(outside());
    }
    if rel.is_empty()
        || candidate
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(outside());
    }
    let root = root
        .canonicalize()
        .map_err(|e| ArtifactError::Io(format!("the workspace: {e}")))?;
    let joined = root.join(candidate);
    let real = match joined.canonicalize() {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A dangling link is outside as far as anyone can tell.
            if std::fs::symlink_metadata(&joined).is_ok() {
                return Err(outside());
            }
            return Err(ArtifactError::Missing(rel.to_string()));
        }
        Err(e) => return Err(ArtifactError::Io(e.to_string())),
    };
    if !real.starts_with(&root) {
        return Err(outside());
    }
    Ok(real)
}

/// The path as recorded: relative, `/` separators.
fn normal(rel: &str) -> String {
    Path::new(rel)
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The file's bytes, opened once and read up to the size limit: what is
/// hashed, scanned and served is the same buffer.
fn load(root: &Path, rel: &str) -> Result<Vec<u8>, ArtifactError> {
    let path = resolve(root, rel)?;
    // Windows does not open a folder as a file: say what it is first.
    if std::fs::metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(ArtifactError::NotAFile(rel.to_string()));
    }
    let f = std::fs::File::open(&path).map_err(|e| ArtifactError::Io(e.to_string()))?;
    let meta = f.metadata().map_err(|e| ArtifactError::Io(e.to_string()))?;
    if !meta.is_file() {
        return Err(ArtifactError::NotAFile(rel.to_string()));
    }
    let too_large = |size| ArtifactError::TooLarge {
        size,
        max: MAX_ARTIFACT_BYTES,
    };
    if meta.len() > MAX_ARTIFACT_BYTES {
        return Err(too_large(meta.len()));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    f.take(MAX_ARTIFACT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ArtifactError::Io(e.to_string()))?;
    if bytes.len() as u64 > MAX_ARTIFACT_BYTES {
        return Err(too_large(bytes.len() as u64));
    }
    Ok(bytes)
}

/// The text a secret is looked for in: UTF-16 (with or without a byte
/// order mark) is decoded, so `NUL-interleaved text` does not hide a key.
fn scan_text(bytes: &[u8]) -> String {
    let nuls = bytes.iter().filter(|b| **b == 0).count();
    let utf16 = bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF])
        || nuls * 4 > bytes.len();
    if !utf16 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let big = bytes.starts_with(&[0xFE, 0xFF]);
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| {
            if big {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        })
        .collect();
    // Both readings: a file with NULs that is not UTF-16 is still scanned
    // as it is, without them.
    let stripped: Vec<u8> = bytes.iter().copied().filter(|b| *b != 0).collect();
    format!(
        "{}\n{}",
        String::from_utf16_lossy(&units),
        String::from_utf8_lossy(&stripped)
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Registers the file at `rel` inside `root` for `task`.
pub fn register(
    root: &Path,
    task: &str,
    rel: &str,
    source: &str,
) -> Result<ArtifactRef, ArtifactError> {
    let bytes = load(root, rel)?;
    if let Some(what) = find_secret(&scan_text(&bytes)) {
        return Err(ArtifactError::Secret(what));
    }
    let sha256 = hex(&Sha256::digest(&bytes));
    let path = normal(rel);
    let id = format!(
        "a-{}",
        &hex(&Sha256::digest(
            format!("{task}\n{path}\n{sha256}").as_bytes()
        ))[..12]
    );
    Ok(ArtifactRef {
        id,
        task: task.to_string(),
        workspace: root.display().to_string(),
        path,
        sha256,
        size: bytes.len() as u64,
        source: source.to_string(),
    })
}

/// The registered file's bytes, if it is still there, unchanged, inside
/// `root`.
fn load_checked(root: &Path, a: &ArtifactRef) -> Result<Vec<u8>, ArtifactError> {
    let bytes = match load(root, &a.path) {
        Err(ArtifactError::TooLarge { size, .. }) => {
            return Err(ArtifactError::Stale {
                expected: a.sha256.clone(),
                found: format!("a file of {size} bytes"),
            })
        }
        other => other?,
    };
    let found = hex(&Sha256::digest(&bytes));
    if bytes.len() as u64 != a.size || found != a.sha256 {
        return Err(ArtifactError::Stale {
            expected: a.sha256.clone(),
            found,
        });
    }
    Ok(bytes)
}

/// Whether the registered file is still there, unchanged, inside `root`.
pub fn check(root: &Path, a: &ArtifactRef) -> Result<(), ArtifactError> {
    load_checked(root, a).map(|_| ())
}

/// Up to `len` bytes (at most [`MAX_READ_BYTES`]) from `offset` of the
/// registered file, from the same bytes that were checked against its
/// hash. In a UTF-8 file the slice keeps whole characters: its start moves
/// forward and its end back to a character boundary, so slices read one
/// after another (`offset` + the text's length) join without damage.
pub fn read(root: &Path, a: &ArtifactRef, offset: u64, len: u64) -> Result<Slice, ArtifactError> {
    let bytes = load_checked(root, a)?;
    let size = bytes.len();
    let mut start = (offset.min(size as u64)) as usize;
    let mut end = start + (len.min(MAX_READ_BYTES) as usize).min(size - start);
    if let Ok(text) = std::str::from_utf8(&bytes) {
        while !text.is_char_boundary(start) {
            start += 1;
        }
        end = end.max(start);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        // A window narrower than one character still moves forward.
        if end == start && start < size && len > 0 {
            end = start + 1;
            while !text.is_char_boundary(end) {
                end += 1;
            }
        }
    }
    Ok(Slice {
        offset: start as u64,
        text: String::from_utf8_lossy(&bytes[start..end]).into_owned(),
        remaining: (size - end) as u64,
    })
}

/// The first secret-looking thing in `text`, named (never quoted).
/// Patterns: private key blocks, Anthropic/OpenAI/GitHub/Slack/AWS style
/// keys, and `password`/`secret`/`token`/`api_key` assignments with a
/// long value.
pub fn find_secret(text: &str) -> Option<String> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some("a private key".into());
    }
    let prefixed: [(&str, usize, &str); 6] = [
        ("sk-ant-", 20, "an Anthropic key"),
        ("sk-proj-", 20, "an OpenAI key"),
        ("ghp_", 30, "a GitHub token"),
        ("github_pat_", 30, "a GitHub token"),
        ("xoxb-", 20, "a Slack token"),
        ("AKIA", 16, "an AWS key"),
    ];
    let token_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    for (prefix, min, what) in prefixed {
        let mut rest = text;
        while let Some(i) = rest.find(prefix) {
            let tail: String = rest[i + prefix.len()..]
                .chars()
                .take_while(|c| token_char(*c))
                .collect();
            if tail.len() >= min {
                return Some(what.into());
            }
            rest = &rest[i + prefix.len()..];
        }
    }
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        for key in ["password", "passwd", "secret", "token", "api_key", "apikey"] {
            let Some(i) = lower.find(key) else { continue };
            let after = lower[i + key.len()..].trim_start_matches(|c: char| {
                c.is_ascii_alphanumeric() || c == '_' || c == '"' || c == '\''
            });
            let Some(value) = after
                .trim_start()
                .strip_prefix(['=', ':'])
                .map(|v| v.trim().trim_matches(|c| c == '"' || c == '\'' || c == ','))
            else {
                continue;
            };
            if value.len() >= 12 && !value.contains(' ') {
                return Some(format!("a {key} value"));
            }
        }
    }
    None
}
