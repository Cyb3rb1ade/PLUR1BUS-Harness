//! Private progress for a single verifier. File identities and change times cover
//! already-consumed bytes as well as future files. No cursor is trusted from the wire.
use super::{
    inventory, limit, lock, open_file, parse_anchor, profile, Anchor, Context, Scan, ACTIVE,
    MAX_BYTES, MAX_ENTRIES,
};
use crate::chain::WRITER;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug)]
struct Restart;
impl std::fmt::Display for Restart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("audit-verify-restart")
    }
}
impl std::error::Error for Restart {}
/// True when the reader observed a different generation and a fresh verification is required.
pub fn restart_required(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<Restart>())
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    id: (u64, u64),
    len: u64,
    change: (i64, i64),
    modified: (i64, i64),
}

#[cfg(unix)]
fn stamp(file: &File) -> io::Result<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok(Stamp {
        id: (m.dev(), m.ino()),
        len: m.len(),
        change: (m.ctime(), m.ctime_nsec()),
        modified: (m.mtime(), m.mtime_nsec()),
    })
}
#[cfg(windows)]
fn stamp(file: &File) -> io::Result<Stamp> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
    };
    let handle = file.as_raw_handle();
    // Both output structures are plain Win32 records. The owned File outlives both calls.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let mut basic: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0
        || unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&mut basic as *mut FILE_BASIC_INFO).cast(),
                size_of_val(&basic) as u32,
            )
        } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(Stamp {
        id: (
            u64::from(info.dwVolumeSerialNumber),
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        ),
        len: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        change: (basic.ChangeTime, 0),
        modified: (basic.LastWriteTime, 0),
    })
}

fn open_snapshot_file(
    dir: &Path,
    name: &str,
    snapshot: &BTreeMap<String, Stamp>,
) -> io::Result<File> {
    let file = open_file(&dir.join(name))?;
    if snapshot.get(name) != Some(&stamp(&file)?) {
        return Err(io::Error::other(Restart));
    }
    Ok(file)
}

#[derive(Default)]
struct FileCursor {
    offset: u64,
    line: usize,
    first: Option<u64>,
    fragment: Vec<u8>,
}
#[derive(Default)]
struct Walk {
    era: usize,
    file: usize,
    anchor: Option<Anchor>,
    cursor: FileCursor,
    scan: Scan,
    current: Option<Value>,
    announced: HashSet<String>,
    previous: Vec<Value>,
}

/// In-memory verification of one home and pin. Drop on error, disconnection or completion.
pub struct Verification {
    dir: PathBuf,
    pin: Option<(u64, String)>,
    snapshot: Option<BTreeMap<String, Stamp>>,
    walk: Walk,
}

impl Verification {
    /// Begin a fresh scan. No files are opened until the first step.
    pub fn new(dir: &Path, pin: Option<(u64, &str)>) -> Self {
        Self {
            dir: dir.into(),
            pin: pin.map(|(n, h)| (n, h.into())),
            snapshot: None,
            walk: Walk::default(),
        }
    }

    /// Take one read lock and charge at most MAX_BYTES and MAX_ENTRIES. None means more work.
    pub fn step(&mut self) -> io::Result<Option<Value>> {
        let _thread = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        let locked = lock(&self.dir)?;
        let mut eras = inventory(&self.dir)?;
        let mut snapshot = BTreeMap::new();
        if let Some(lock) = &locked {
            snapshot.insert("audit-chain.lock".into(), stamp(&lock.0)?);
        } else if !eras.is_empty() {
            return Err(io::Error::other("audit lock unavailable"));
        }
        eras.entry((0, String::new())).or_default();
        for era in eras.values_mut() {
            era.files.sort_unstable();
            for name in era.files.iter().map(|f| &f.1).chain(era.anchor.iter()) {
                snapshot.insert(name.clone(), stamp(&open_file(&self.dir.join(name))?)?);
            }
        }
        if let Some(old) = &self.snapshot {
            if *old != snapshot {
                // A raw append can precede its anchor update. Re-read the prefix even
                // for growth on the same inode: growth alone cannot prove append-only.
                let growth = old
                    .get(ACTIVE)
                    .zip(snapshot.get(ACTIVE))
                    .is_some_and(|(a, b)| a.id == b.id && b.len > a.len);
                if growth
                    && old.len() == snapshot.len()
                    && old
                        .iter()
                        .all(|(k, v)| k == ACTIVE || snapshot.get(k) == Some(v))
                {
                    self.walk = Walk::default();
                } else {
                    return Err(io::Error::other(Restart));
                }
            }
        }
        let snapshot = self.snapshot.insert(snapshot);
        let mut budget = Budget {
            bytes: MAX_BYTES,
            entries: MAX_ENTRIES,
        };
        let pin = self.pin.as_ref().map(|(n, h)| (*n, h.as_str()));
        let walk = &mut self.walk;
        for ((_, suffix), era) in eras.iter().skip(walk.era) {
            if walk.anchor.is_none() {
                let anchor = if let Some(name) = &era.anchor {
                    let mut file = open_snapshot_file(&self.dir, name, snapshot)?;
                    let len = usize::try_from(file.metadata()?.len()).map_err(|_| limit())?;
                    if len > MAX_BYTES {
                        return Err(limit());
                    }
                    if len > budget.bytes {
                        return Ok(None);
                    }
                    budget.bytes -= len;
                    let mut raw = vec![0; len];
                    file.read_exact(&mut raw)?;
                    parse_anchor(&raw)
                } else {
                    Anchor::Absent
                };
                walk.anchor = Some(anchor);
            }
            let aside = !suffix.is_empty();
            let ctx = Context {
                aside,
                anchor: walk.anchor.take().ok_or_else(limit)?,
                pin: if aside { None } else { pin },
            };
            while let Some((_, name, rotated)) = era.files.get(walk.file) {
                let file = open_snapshot_file(&self.dir, name, snapshot)?;
                let size = file.metadata()?.len();
                if !walk
                    .cursor
                    .consume(file, size, name, &ctx, &mut walk.scan, &mut budget)?
                {
                    walk.anchor = Some(ctx.anchor);
                    return Ok(None);
                }
                if (!aside || walk.scan.total == 0)
                    && walk.cursor.first.is_some()
                    && rotated.is_some()
                    && walk.cursor.first != *rotated
                {
                    walk.scan
                        .finding("file-name-mismatch", name, Some(1), walk.cursor.first);
                }
                if (!aside || walk.scan.total == 0) && !walk.cursor.fragment.is_empty() {
                    walk.scan
                        .finding("torn-tail", name, Some(walk.cursor.line + 1), None);
                }
                walk.file += 1;
                walk.cursor = FileCursor::default();
                if aside && walk.scan.total > 0 {
                    break;
                }
            }
            let result = profile(
                era,
                suffix,
                walk.announced.contains(suffix),
                &ctx,
                std::mem::take(&mut walk.scan),
            );
            if aside {
                walk.previous.push(result);
            } else {
                walk.announced = result["reanchors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r["suffix"].as_str().map(str::to_owned))
                    .collect();
                walk.current = Some(result);
            }
            walk.era += 1;
            walk.file = 0;
        }
        let mut result = walk
            .current
            .take()
            .ok_or_else(|| io::Error::other("verification already complete"))?;
        result["previousChains"] = Value::Array(std::mem::take(&mut walk.previous));
        Ok(Some(result))
    }
}

struct Budget {
    bytes: usize,
    entries: usize,
}

impl FileCursor {
    fn consume(
        &mut self,
        mut file: File,
        size: u64,
        name: &str,
        ctx: &Context,
        scan: &mut Scan,
        budget: &mut Budget,
    ) -> io::Result<bool> {
        file.seek(SeekFrom::Start(self.offset))?;
        let mut block = [0; 32 * 1024];
        while self.offset < size {
            if budget.bytes == 0 || budget.entries == 0 {
                return Ok(false);
            }
            let n = (size - self.offset).min(block.len().min(budget.bytes) as u64) as usize;
            file.read_exact(&mut block[..n])?;
            budget.bytes -= n;
            for part in block[..n].split_inclusive(|&b| b == b'\n') {
                if budget.entries == 0 {
                    return Ok(false);
                }
                self.offset += part.len() as u64;
                let complete = part.last() == Some(&b'\n');
                let content = if complete {
                    &part[..part.len() - 1]
                } else {
                    part
                };
                if self.fragment.len() + content.len() > MAX_BYTES {
                    return Err(limit());
                }
                self.fragment.extend_from_slice(content);
                if complete {
                    budget.entries -= 1;
                    self.line += 1;
                    scan.line(name, &self.fragment, self.line, &mut self.first, ctx)?;
                    self.fragment.clear();
                    if ctx.aside && scan.total > 0 {
                        return Ok(true);
                    }
                }
            }
        }
        if !self.fragment.is_empty() {
            if budget.entries == 0 {
                return Ok(false);
            }
            budget.entries -= 1;
        }
        Ok(true)
    }
}
