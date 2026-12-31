//! The texts of Linux's `/proc/<pid>`, taken apart without a copy.

/// What is used of `/proc/<pid>/stat`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Stat {
    pub parent: u32,
    /// The kernel's word for the program, cut to 15 bytes.
    pub tag: [u8; 16],
    /// In ticks of the clock.
    pub cpu: u64,
    pub threads: u32,
    /// Ticks since the boot.
    pub start: u64,
    pub pages: u64,
}

fn number(word: &[u8]) -> Option<u64> {
    std::str::from_utf8(word).ok()?.parse().ok()
}

/// (The word in brackets may have spaces and brackets of its own.)
pub(super) fn stat(text: &[u8]) -> Option<Stat> {
    let open = text.iter().position(|b| *b == b'(')?;
    let close = text.iter().rposition(|b| *b == b')')?;
    let word = text.get(open + 1..close)?;
    let mut tag = [0; 16];
    let len = word.len().min(tag.len());
    tag[..len].copy_from_slice(&word[..len]);
    // state parent … (14, 15) CPU … (20) threads … (22) start, size, pages
    let mut words = text
        .get(close + 1..)?
        .split(|b| b.is_ascii_whitespace())
        .filter(|w| !w.is_empty())
        .skip(1);
    let parent = number(words.next()?)?;
    let user = number(words.nth(9)?)?;
    let kernel = number(words.next()?)?;
    let threads = number(words.nth(4)?)?;
    let start = number(words.nth(1)?)?;
    let pages = number(words.nth(1)?)?;
    Some(Stat {
        parent: u32::try_from(parent).ok()?,
        tag,
        cpu: user.saturating_add(kernel),
        threads: u32::try_from(threads).unwrap_or(u32::MAX),
        start,
        pages,
    })
}

/// Bytes read from and written to disks, of `/proc/<pid>/io`.
pub(super) fn io(text: &[u8]) -> Option<(u64, u64)> {
    let of = |name: &[u8]| {
        let line = text.split(|b| *b == b'\n');
        let value = line.filter_map(|l| l.strip_prefix(name)).next()?;
        number(value.trim_ascii())
    };
    Some((of(b"read_bytes:")?, of(b"write_bytes:")?))
}

pub(super) fn word(tag: &[u8; 16]) -> &str {
    let end = tag.iter().position(|b| *b == 0).unwrap_or(tag.len());
    match std::str::from_utf8(&tag[..end]) {
        Ok(word) => word,
        // (Cut in the middle of a letter.)
        Err(err) => std::str::from_utf8(&tag[..err.valid_up_to()]).unwrap_or(""),
    }
}
