//! Bounded, read-only RPC verification of the current chain and its archived eras.
//! Readers share the writers' SQLite range and process mutex. They never repair a tail.
use super::{
    hash_line, parse_anchor, parse_value, Anchor, OsLock, ACTIVE, ANCHOR, GENESIS,
    REANCHORED_ACTION, WRITER,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;

/// Total content bytes, including every era and anchor, per request.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Complete lines and torn fragments, including malformed entries, per request.
pub const MAX_ENTRIES: usize = 32_768;
const MAX_DIRECTORY_ENTRIES: usize = 4096;

fn limit() -> io::Error {
    io::Error::other("audit verification read limit")
}

fn open_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("audit reparse point"));
        }
    }
    if !meta.is_file() {
        return Err(io::Error::other("expected regular audit file"));
    }
    Ok(file)
}

struct Budget {
    bytes: usize,
    entries: usize,
}
impl Budget {
    fn read(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        let mut file = open_file(path)?;
        let size = usize::try_from(file.metadata()?.len()).map_err(|_| limit())?;
        self.bytes = self.bytes.checked_sub(size).ok_or_else(limit)?;
        let mut bytes = vec![0; size];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
    fn entry(&mut self) -> io::Result<()> {
        self.entries = self.entries.checked_sub(1).ok_or_else(limit)?;
        Ok(())
    }
}

fn rotated_seq(name: &str) -> Option<u64> {
    let seq = name.strip_prefix("audit-chain.")?.strip_suffix(".jsonl")?;
    (seq.len() == 10 && seq.bytes().all(|b| b.is_ascii_digit()))
        .then(|| seq.parse().ok())
        .flatten()
}
fn suffix_num(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("pre-reanchor-")?;
    ((1..=16).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

#[derive(Default)]
struct Era {
    files: Vec<(bool, String, Option<u64>)>,
    anchor: Option<String>,
}

fn inventory(dir: &Path) -> io::Result<BTreeMap<(u64, String), Era>> {
    let mut eras = BTreeMap::<_, Era>::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(eras),
        Err(e) => return Err(e),
    };
    for (index, entry) in entries.enumerate() {
        if index >= MAX_DIRECTORY_ENTRIES {
            return Err(limit());
        }
        let Ok(name) = entry?.file_name().into_string() else {
            continue;
        };
        let (base, suffix) = name
            .split_once(".pre-reanchor-")
            .map_or((name.as_str(), ""), |(base, _)| {
                (base, &name[base.len() + 1..])
            });
        let order = if suffix.is_empty() {
            0
        } else if let Some(n) = suffix_num(suffix) {
            n
        } else {
            continue;
        };
        let seq = rotated_seq(base);
        let active = base == ACTIVE;
        if !active && base != ANCHOR && seq.is_none() {
            continue;
        }
        let era = eras.entry((order, suffix.to_owned())).or_default();
        if base == ANCHOR {
            era.anchor = Some(name);
        } else {
            era.files.push((active, name, seq));
        }
    }
    Ok(eras)
}

struct Scan {
    count: usize,
    last_seq: u64,
    hash: String,
    known: bool,
    started: bool,
    findings: Vec<Value>,
    total: usize,
    reanchors: Vec<Value>,
    anchor_hash: Option<String>,
    pinned: Option<(String, String, usize)>,
}
impl Default for Scan {
    fn default() -> Self {
        Self {
            count: 0,
            last_seq: 0,
            hash: GENESIS.into(),
            known: true,
            started: false,
            findings: vec![],
            total: 0,
            reanchors: vec![],
            anchor_hash: None,
            pinned: None,
        }
    }
}
impl Scan {
    fn finding(&mut self, code: &str, file: &str, line: Option<usize>, seq: Option<u64>) {
        self.total += 1;
        if self.findings.len() < 50 {
            self.findings
                .push(json!({ "code":code, "file":file, "line":line, "seq":seq }));
        }
    }

    fn file(
        &mut self,
        name: &str,
        bytes: &[u8],
        rotated: Option<u64>,
        context: &Context,
        budget: &mut Budget,
    ) -> io::Result<()> {
        let mut first = None;
        for (i, chunk) in bytes.split_inclusive(|&b| b == b'\n').enumerate() {
            budget.entry()?;
            let n = i + 1;
            let Some(line) = chunk.strip_suffix(b"\n") else {
                if first.is_some() && rotated.is_some() && first != rotated {
                    self.finding("file-name-mismatch", name, Some(1), first);
                    if context.aside {
                        return Ok(());
                    }
                }
                self.finding("torn-tail", name, Some(n), None);
                return Ok(());
            };
            let text = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
            let doc: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let Ok(parsed) = parse_value(&doc) else {
                self.finding("line-malformed", name, Some(n), None);
                if context.aside {
                    return Ok(());
                }
                self.started = true;
                self.known = false;
                self.hash = hash_line(&text);
                continue;
            };
            let seq = parsed.seq;
            first.get_or_insert(seq);
            if !self.started {
                if parsed.prev != GENESIS || seq != 1 {
                    self.finding("prefix-missing", name, Some(n), Some(seq));
                }
            } else {
                if parsed.prev != self.hash {
                    self.finding("hash-mismatch", name, Some(n), Some(seq));
                }
                if (!context.aside || self.total == 0) && self.known && seq != self.last_seq + 1 {
                    self.finding("seq-gap", name, Some(n), Some(seq));
                }
            }
            if context.aside && self.total > 0 {
                return Ok(());
            }
            self.hash = hash_line(&text);
            self.count += 1;
            self.started = true;
            self.known = true;
            self.last_seq = seq;
            if matches!(context.anchor, Anchor::At(v, _) if v == seq) {
                self.anchor_hash = Some(self.hash.clone());
            }
            if context.pin.is_some_and(|(v, _)| v == seq) {
                self.pinned = Some((self.hash.clone(), name.into(), n));
            }
            let rec = &doc["rec"];
            if !context.aside && rec["action"] == REANCHORED_ACTION {
                let suffix = rec["detail"]["asideSuffix"]
                    .as_str()
                    .filter(|s| suffix_num(s).is_some());
                self.reanchors.push(json!({"seq":seq,"file":name,"line":n,"at":rec["at"].as_number(),"suffix":suffix}));
            }
        }
        if first.is_some() && rotated.is_some() && first != rotated {
            self.finding("file-name-mismatch", name, Some(1), first);
        }
        Ok(())
    }
}

struct Context<'a> {
    aside: bool,
    anchor: Anchor,
    pin: Option<(u64, &'a str)>,
}

fn profile(
    dir: &Path,
    mut era: Era,
    suffix: &str,
    announced: bool,
    pin: Option<(u64, &str)>,
    budget: &mut Budget,
) -> io::Result<Value> {
    let anchor = match &era.anchor {
        Some(name) => parse_anchor(&budget.read(&dir.join(name))?),
        None => Anchor::Absent,
    };
    let ctx = Context {
        aside: !suffix.is_empty(),
        anchor,
        pin,
    };
    let mut scan = Scan::default();
    era.files.sort_unstable();
    for (_, name, rotated) in &era.files {
        scan.file(name, &budget.read(&dir.join(name))?, *rotated, &ctx, budget)?;
        if ctx.aside && scan.total > 0 {
            break;
        }
    }
    let (status, seq) = match &ctx.anchor {
        Anchor::Absent => ("absent", None),
        Anchor::Invalid => ("invalid", None),
        Anchor::At(seq, hash) => (
            if *seq > scan.last_seq {
                "ahead"
            } else if scan.anchor_hash.as_ref() != Some(hash) {
                "mismatch"
            } else if *seq == scan.last_seq {
                "match"
            } else {
                "behind"
            },
            Some(*seq),
        ),
    };
    let mut answer = json!({"files":era.files.len(),"records":scan.count,"lastSeq":scan.last_seq,"lastHash":(scan.count>0).then_some(&scan.hash),"anchor":{"status":status,"seq":seq}});
    if ctx.aside {
        answer["suffix"] = json!(suffix);
        answer["announced"] = json!(announced);
        answer["intact"] = json!(scan.total == 0 && matches!(status, "match" | "behind"));
        answer["firstBreak"] = scan.findings.into_iter().next().unwrap_or(Value::Null);
    } else {
        match status {
            "absent" if scan.count > 0 => scan.finding("anchor-missing", ANCHOR, None, None),
            "invalid" => scan.finding("anchor-invalid", ANCHOR, None, None),
            "ahead" => scan.finding(
                "truncated",
                era.files.last().map_or(ACTIVE, |f| &f.1),
                None,
                seq,
            ),
            "mismatch" => scan.finding("anchor-mismatch", ANCHOR, None, seq),
            _ => {}
        }
        if let Some((seq, hash)) = pin {
            match scan.pinned.take() {
                None => scan.finding("pin-missing", ACTIVE, None, Some(seq)),
                Some((found, name, n)) if found != hash => {
                    scan.finding("pin-mismatch", &name, Some(n), Some(seq))
                }
                _ => {}
            }
        }
        answer["ok"] = json!(scan.total == 0);
        answer["findingsTotal"] = json!(scan.total);
        answer["findings"] = Value::Array(scan.findings);
        answer["reanchors"] = Value::Array(scan.reanchors);
    }
    Ok(answer)
}

/// Verify the log and an optional external pin without creating a lock file, healing a tail, or writing the marker.
pub fn read(dir: &Path, pin: Option<(u64, &str)>) -> io::Result<Value> {
    let _thread = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    match dir.symlink_metadata() {
        Ok(meta) if !meta.is_dir() => return Err(io::Error::other("expected audit directory")),
        #[cfg(windows)]
        Ok(meta) if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 => {
            return Err(io::Error::other("audit directory reparse point"))
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let lock = dir.join("audit-chain.lock");
    let file = match open_file(&lock) {
        Ok(file) => Some(file),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let _lock = file.map(|file| OsLock::wait(file, false)).transpose()?;
    let mut eras = inventory(dir)?;
    // A virgin home has no lock or chain. If a writer started meanwhile we cannot certify its bytes.
    if _lock.is_none() && !eras.is_empty() {
        return Err(io::Error::other("audit lock unavailable"));
    }
    let mut budget = Budget {
        bytes: MAX_BYTES,
        entries: MAX_ENTRIES,
    };
    let current = eras.remove(&(0, String::new())).unwrap_or_default();
    let mut result = profile(dir, current, "", false, pin, &mut budget)?;
    let names: HashSet<_> = result["reanchors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["suffix"].as_str())
        .collect();
    let mut previous = Vec::new();
    for ((_, suffix), era) in eras {
        previous.push(profile(
            dir,
            era,
            &suffix,
            names.contains(suffix.as_str()),
            None,
            &mut budget,
        )?);
    }
    result["previousChains"] = Value::Array(previous);
    Ok(result)
}
