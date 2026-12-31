//! What `NtQuerySystemInformation(SystemProcessInformation)` writes, taken
//! apart: records that say how far away the next one is. Nothing in them is
//! believed: what points outside of the buffer ends the list or is left out.
//! (Of 64-bit systems only; the fields stand elsewhere on others.)

/// One record without its threads.
const RECORD: usize = 256;
/// Longest name that is read: files have no longer ones.
const NAME: usize = 2 * 255;

/// What is used of one record. Times are 100 ns, sizes bytes.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Record {
    pub pid: u32,
    pub parent: u32,
    /// Since 1601.
    pub start: u64,
    pub cpu: u64,
    pub rss: u64,
    pub threads: u32,
    pub rd: u64,
    pub wr: u64,
    /// Where in the buffer its file name is: from, to.
    pub name: (usize, usize),
}

fn n4(buf: &[u8], at: usize) -> Option<u32> {
    let bytes = buf.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn n8(buf: &[u8], at: usize) -> Option<u64> {
    let bytes = buf.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

/// `base`: the address the buffer had when it was written, for the names'
/// pointers.
pub(super) fn records(buf: &[u8], base: u64) -> Vec<Record> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(record) = buf.get(at..).and_then(|b| b.get(..RECORD)) {
        out.extend(one(record, buf.len(), base));
        let next = n4(record, 0).unwrap_or(0) as usize;
        // (0: the last one. A step that is shorter than a record is none.)
        if next < RECORD {
            break;
        }
        let Some(to) = at.checked_add(next) else {
            break;
        };
        at = to;
    }
    out
}

fn one(r: &[u8], whole: usize, base: u64) -> Option<Record> {
    let pid = u32::try_from(n8(r, 80)?).ok()?;
    // (0 stands for the time in which nothing ran.)
    if pid == 0 {
        return None;
    }
    let len = usize::from(u16::from_le_bytes(r.get(56..58)?.try_into().ok()?));
    let from = n8(r, 64)?.checked_sub(base);
    let from = from.and_then(|n| usize::try_from(n).ok());
    let name = from
        .and_then(|from| Some((from, from.checked_add(len)?)))
        .filter(|(_, to)| len <= NAME && len.is_multiple_of(2) && *to <= whole);
    Some(Record {
        pid,
        parent: u32::try_from(n8(r, 88)?).unwrap_or(0),
        start: n8(r, 32)?,
        cpu: n8(r, 40)?.saturating_add(n8(r, 48)?),
        rss: n8(r, 144)?,
        threads: n4(r, 4)?,
        rd: n8(r, 232)?,
        wr: n8(r, 240)?,
        name: name.unwrap_or((0, 0)),
    })
}

/// The name a [`Record`] points to, into `out`.
pub(super) fn name(buf: &[u8], (from, to): (usize, usize), out: &mut String) {
    out.clear();
    let bytes = buf.get(from..to).unwrap_or(&[]);
    let units = bytes
        .chunks_exact(2)
        .map(|two| u16::from_le_bytes([two[0], two[1]]));
    out.extend(char::decode_utf16(units).map(|c| c.unwrap_or('?')));
}
