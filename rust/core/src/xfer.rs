//! Shared helpers for copying files over the clipboard channel (Share screen).
//!
//! RDP moves files on the same channel as clipboard text: one side advertises a
//! file list, the other asks for each file's bytes. These helpers are the parts
//! both the viewer and the Host need — building the list of files to offer,
//! turning a received name into a safe local name, and the size limit — so the
//! two sides agree. The actual send/receive loops live with each side.

use std::path::{Path, PathBuf};

use ironrdp_cliprdr::pdu::{
    ClipboardFileAttributes, ClipboardGeneralCapabilityFlags, FileContentsFlags,
    FileContentsRequest, FileDescriptor,
};

/// Most bytes asked for in one piece. Files of any size travel as a series of
/// pieces written straight to disk, so memory use stays small.
pub const CHUNK: u32 = 128 * 1024;

/// Smallest piece asked for (on a slow line pieces shrink so each answer
/// passes quickly).
const MIN_PIECE: u32 = 16 * 1024;

/// Most pieces on the way at once.
pub const PIECES_ON_THE_WAY: usize = 4;

/// Bytes asked for before anything has arrived (the speed is not known yet).
const START_ON_THE_WAY: u64 = 128 * 1024;
/// Fewest and most bytes kept on the way.
const MIN_ON_THE_WAY: u64 = 64 * 1024;
const MAX_ON_THE_WAY: u64 = CHUNK as u64 * PIECES_ON_THE_WAY as u64;
/// Bytes kept on the way are what the line carries in this time. The other
/// side sends each answer in one go, and the video confirmations it sends
/// wait behind whatever is queued: keeping the queue this short keeps the
/// picture moving during a copy, even over a slow upload.
const QUEUE_SECS: f64 = 0.2;
/// How long the speed is measured before the amount on the way is adjusted.
const MEASURE_EVERY: std::time::Duration = std::time::Duration::from_millis(300);

/// How many bytes a copy keeps on the way: follows the speed the pieces
/// really arrive at, so the line never holds more than [`QUEUE_SECS`] of
/// file data.
#[derive(Debug)]
struct Pace {
    on_the_way: u64,
    since: Option<std::time::Instant>,
    bytes: u64,
}

impl Pace {
    fn new() -> Self {
        Self {
            on_the_way: START_ON_THE_WAY,
            since: None,
            bytes: 0,
        }
    }

    /// Size of each piece to ask for: at least two pieces fit on the way,
    /// so the line stays busy while one answer travels.
    fn piece(&self) -> u32 {
        u32::try_from(self.on_the_way / 2)
            .unwrap_or(CHUNK)
            .clamp(MIN_PIECE, CHUNK)
    }

    /// `bytes` of a piece arrived at `now`.
    fn arrived(&mut self, bytes: usize, now: std::time::Instant) {
        let since = *self.since.get_or_insert(now);
        self.bytes = self.bytes.saturating_add(bytes as u64);
        let took = now.duration_since(since);
        if took < MEASURE_EVERY {
            return;
        }
        let speed = self.bytes as f64 / took.as_secs_f64();
        // Grow at most double per step (the speed seen is held back by the
        // amount on the way), shrink at once.
        let wanted = (speed * QUEUE_SECS) as u64;
        self.on_the_way = wanted
            .min(self.on_the_way.saturating_mul(2))
            .clamp(MIN_ON_THE_WAY, MAX_ON_THE_WAY);
        self.since = Some(now);
        self.bytes = 0;
    }
}

/// Request ids for pieces, unique across copies, so an answer meant for an
/// earlier or stopped copy is never taken for a piece of this one.
static NEXT_STREAM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// Most bytes answered for one request (a peer may ask for more than
/// [`CHUNK`]; it then simply asks again for the rest).
pub const MAX_SERVE: u64 = 8 * 1024 * 1024;

/// Most files and folders in one copy.
pub const MAX_ITEMS: usize = 20_000;

/// Longest name with its folder path that the protocol carries (259 UTF-16
/// characters plus the terminator).
const MAX_WIRE_NAME: usize = 259;

/// Capabilities to advertise so both plain text and file streams work. Long
/// format names carry "FileGroupDescriptorW"; the paths flag keeps the source
/// folder off the wire.
pub fn file_caps() -> ClipboardGeneralCapabilityFlags {
    ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
        | ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
        | ClipboardGeneralCapabilityFlags::FILECLIP_NO_FILE_PATHS
}

/// A file or folder lined up to send: the descriptor for the wire (name, the
/// folder path inside the copy, size), the real path, and the size (0 for a
/// folder).
pub struct Outgoing {
    pub descriptor: FileDescriptor,
    pub path: PathBuf,
    pub size: u64,
    pub is_dir: bool,
}

/// Builds the offer for a set of copied files and folders. Folders are sent
/// with everything inside them (each folder listed before its contents).
/// Missing items, links and names too long for the protocol are left out;
/// at most [`MAX_ITEMS`] entries.
pub fn offer(paths: &[PathBuf]) -> Vec<Outgoing> {
    let mut out = Vec::new();
    for p in paths {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        add_entry(&mut out, p, name, None);
    }
    out
}

fn add_entry(out: &mut Vec<Outgoing>, path: &Path, name: &str, relative: Option<&str>) {
    if out.len() >= MAX_ITEMS {
        return;
    }
    // symlink_metadata: links are not followed (no loops, nothing outside).
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    let wire_len =
        relative.map_or(0, |r| r.encode_utf16().count() + 1) + name.encode_utf16().count();
    if wire_len > MAX_WIRE_NAME {
        return;
    }
    let with_path = |d: FileDescriptor| match relative {
        Some(r) => d.with_relative_path(r.to_owned()),
        None => d,
    };
    if meta.is_file() {
        let size = meta.len();
        let mut descriptor = FileDescriptor::new(name)
            .with_file_size(size)
            .with_attributes(ClipboardFileAttributes::ARCHIVE);
        // Tells the other side whether it is still the same file.
        if let Some(time) = meta.modified().ok().and_then(windows_time) {
            descriptor = descriptor.with_last_write_time(time);
        }
        out.push(Outgoing {
            descriptor: with_path(descriptor),
            path: path.to_path_buf(),
            size,
            is_dir: false,
        });
    } else if meta.is_dir() {
        out.push(Outgoing {
            descriptor: with_path(
                FileDescriptor::new(name)
                    .with_file_size(0)
                    .with_attributes(ClipboardFileAttributes::DIRECTORY),
            ),
            path: path.to_path_buf(),
            size: 0,
            is_dir: true,
        });
        let inner = match relative {
            Some(r) => format!("{r}\\{name}"),
            None => name.to_owned(),
        };
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        let mut children: Vec<_> = entries.filter_map(Result::ok).collect();
        children.sort_by_key(std::fs::DirEntry::file_name);
        for child in children {
            let child_name = child.file_name();
            let Some(child_name) = child_name.to_str() else {
                continue;
            };
            add_entry(out, &child.path(), child_name, Some(&inner));
        }
    }
}

/// A time the way Windows counts it: steps of 100 ns since 1601.
fn windows_time(time: std::time::SystemTime) -> Option<u64> {
    const TO_1970: u64 = 11_644_473_600;
    let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    since
        .as_secs()
        .checked_add(TO_1970)?
        .checked_mul(10_000_000)?
        .checked_add(u64::from(since.subsec_nanos() / 100))
}

/// Reads up to `len` bytes (at most [`MAX_SERVE`]) of `path` from `position`,
/// to answer a request for a piece of a file this side offered.
pub fn read_range(path: &Path, position: u64, len: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(position)).ok()?;
    let cap = len.min(MAX_SERVE);
    let mut buf = vec![0u8; usize::try_from(cap).ok()?];
    let mut read = 0usize;
    while read < buf.len() {
        match f.read(&mut buf[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(_) => return None,
        }
    }
    buf.truncate(read);
    Some(buf)
}

/// Turns a name received from the other side into a safe base file name, or
/// `None` if it is unusable. Strips any directory part (both `/` and `\`),
/// rejects `.`/`..`, empty names, Windows device names, control characters,
/// characters Windows does not allow in names (a `:` would make `C:name` a
/// path on drive C:, outside the folder the file belongs in), names ending in
/// a dot or space, names longer than 255 characters, and names with invisible
/// text-direction characters (they can make `report\u{202E}fdp.exe` show as
/// `reportexe.pdf`, hiding that the file is a program).
pub fn safe_file_name(raw: &str) -> Option<String> {
    // Keep only the last path component, however it was separated.
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    if base.is_empty() || base == "." || base == ".." {
        return None;
    }
    if base.chars().any(|c| {
        c.is_control()
            || is_direction_mark(c)
            || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
    }) {
        return None;
    }
    if base.ends_with(['.', ' ']) || base.chars().count() > 255 {
        return None;
    }
    // Reserved Windows device names (CON, NUL, COM1, …) are unsafe to create.
    if ironrdp_cliprdr::is_windows_device_name(base) {
        return None;
    }
    Some(base.to_owned())
}

/// Invisible characters that change the direction text is shown in (Unicode
/// bidirectional controls and marks).
fn is_direction_mark(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// True when `path` is `dir` followed only by plain names (no drive, root,
/// `..` or `.` parts).
fn stays_inside(dir: &Path, path: &Path) -> bool {
    use std::path::Component;
    path.strip_prefix(dir)
        .is_ok_and(|rest| rest.components().all(|c| matches!(c, Component::Normal(_))))
}

/// A path under `dir` for `name` that does not clash with an existing file:
/// `report.pdf`, then `report (1).pdf`, and so on.
/// Empties a Received folder before new files arrive: the clipboard now
/// points at the new files, so earlier ones are no longer needed, and the new
/// ones keep their own names instead of "name (2)". Links inside are removed
/// as links, never followed. Returns how many entries were removed.
pub fn clear_received(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        let ok = if is_dir {
            std::fs::remove_dir_all(&path).is_ok()
        } else {
            std::fs::remove_file(&path).is_ok()
        };
        if ok {
            removed += 1;
        }
    }
    removed
}

pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_owned();
    let ext = path.extension().and_then(|s| s.to_str());
    for n in 1..10_000 {
        let next = match ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = dir.join(&next);
        if !candidate.exists() {
            return candidate;
        }
    }
    // Extremely unlikely; fall back to the plain name.
    dir.join(name)
}

/// One file or folder the other side offers (name and folder path already
/// made safe by the clipboard library).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteItem {
    pub name: String,
    /// Folder path inside the copy, `\\`-separated; `None` at the top.
    pub relative_path: Option<String>,
    /// `None` if the sender did not say.
    pub size: Option<u64>,
    pub is_dir: bool,
    /// When the file was last changed (Windows time), if the sender said.
    pub modified: Option<u64>,
}

impl RemoteItem {
    pub fn from_descriptor(d: &FileDescriptor) -> Self {
        Self {
            name: d.name.clone(),
            relative_path: d.relative_path.clone().filter(|p| !p.is_empty()),
            size: d.file_size,
            is_dir: d
                .attributes
                .is_some_and(|a| a.contains(ClipboardFileAttributes::DIRECTORY)),
            modified: d.last_write_time.filter(|t| *t != 0),
        }
    }
}

/// What to do next while receiving.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Ask the other side for these pieces (in this order).
    Request(Vec<FileContentsRequest>),
    /// Everything has arrived (or was skipped); these are the top-level files
    /// and folders written, for the clipboard.
    Done(Vec<PathBuf>),
}

struct Current {
    index: usize,
    part: PathBuf,
    dest: PathBuf,
    file: std::fs::File,
    /// Bytes written to the file so far.
    done: u64,
    size: Option<u64>,
    /// Where the next piece to ask for starts.
    asked_to: u64,
    /// Pieces asked for and not yet written, oldest first: request id and
    /// bytes asked.
    on_the_way: std::collections::VecDeque<(u32, u32)>,
    /// Pieces that arrived before an older one (kept until it is written).
    early: std::collections::HashMap<u32, Vec<u8>>,
    /// After a break: what the file held from here on. It must arrive the same
    /// again, else it is another file and starts from the beginning.
    expect: std::collections::VecDeque<u8>,
}

impl Current {
    /// Whether these bytes are the ones the file held before the break.
    fn as_before(&mut self, bytes: &[u8]) -> bool {
        let n = bytes.len().min(self.expect.len());
        self.expect.drain(..n).eq(bytes[..n].iter().copied())
    }

    /// The file from its beginning again.
    fn start_over(&mut self) -> std::io::Result<()> {
        use std::io::Seek as _;
        self.file.set_len(0)?;
        self.file.rewind()?;
        self.done = 0;
        self.asked_to = 0;
        self.on_the_way.clear();
        self.early.clear();
        self.expect.clear();
        Ok(())
    }
}

/// Receives a copied set of files and folders into a folder, one file at a
/// time, each in pieces of [`CHUNK`] written straight to disk (a `.part` file
/// renamed when complete). Top-level names that already exist get " (1)" etc.
/// Dropping it mid-way removes the unfinished file.
pub struct Receiver {
    items: Vec<RemoteItem>,
    dests: Vec<Option<PathBuf>>,
    top_level: Vec<PathBuf>,
    next: usize,
    current: Option<Current>,
    data_id: Option<u32>,
    /// Total bytes announced (for "receiving …" messages).
    pub total_bytes: u64,
    /// Bytes written so far, over all files.
    received: u64,
    /// Last progress reported ([`Receiver::progress`]), in percent.
    reported: u8,
    pace: Pace,
    /// `None` once the copy has stopped half-way ([`Receiver::pause`]).
    in_use: Option<InUse>,
}

impl Receiver {
    /// Plans where each item goes under `dir`, creates the folders, and
    /// returns the first step.
    pub fn start(items: Vec<RemoteItem>, data_id: Option<u32>, dir: &Path) -> (Self, Step) {
        let items: Vec<RemoteItem> = items.into_iter().take(MAX_ITEMS).collect();
        let _ = std::fs::create_dir_all(dir);
        let mut tops: std::collections::HashMap<String, PathBuf> = std::collections::HashMap::new();
        let mut top_level = Vec::new();
        let mut dests = Vec::with_capacity(items.len());
        let mut total_bytes = 0u64;
        for item in &items {
            let mut parts: Vec<String> = item
                .relative_path
                .as_deref()
                .map(|p| p.split(['\\', '/']).map(str::to_owned).collect())
                .unwrap_or_default();
            parts.push(item.name.clone());
            // Every component must be a safe plain name.
            let safe: Option<Vec<String>> = parts.iter().map(|c| safe_file_name(c)).collect();
            let Some(safe) = safe.filter(|v| !v.is_empty()) else {
                dests.push(None);
                continue;
            };
            let top = tops.entry(safe[0].clone()).or_insert_with(|| {
                let p = unique_path(dir, &safe[0]);
                top_level.push(p.clone());
                p
            });
            let mut dest = top.clone();
            for c in &safe[1..] {
                dest.push(c);
            }
            // Belt and braces: whatever the names were, the result must be a
            // plain path inside `dir`.
            if !stays_inside(dir, &dest) {
                dests.push(None);
                continue;
            }
            if item.is_dir {
                let _ = std::fs::create_dir_all(&dest);
            } else {
                total_bytes = total_bytes.saturating_add(item.size.unwrap_or(0));
            }
            dests.push(Some(dest));
        }
        let mut r = Self {
            items,
            dests,
            top_level,
            next: 0,
            current: None,
            data_id,
            total_bytes,
            received: 0,
            reported: 0,
            pace: Pace::new(),
            in_use: Some(InUse::received(dir)),
        };
        let step = r.advance();
        (r, step)
    }

    /// Number of files (not folders) in this copy.
    pub fn file_count(&self) -> usize {
        self.items.iter().filter(|i| !i.is_dir).count()
    }

    /// A piece arrived for `stream_id` (`None` = the other side failed).
    /// Pieces are written in the order they were asked for.
    pub fn on_data(&mut self, stream_id: u32, data: Option<&[u8]>) -> Option<Step> {
        let cur = self.current.as_mut()?;
        if !cur.on_the_way.iter().any(|&(id, _)| id == stream_id) {
            return None; // not ours (an older copy, or a file given up)
        }
        let Some(bytes) = data else {
            self.abandon();
            return Some(self.advance());
        };
        self.pace.arrived(bytes.len(), std::time::Instant::now());
        cur.early.insert(stream_id, bytes.to_vec());
        // Write every piece that is next in line.
        let mut finished = false;
        while let Some(&(id, asked)) = cur.on_the_way.front() {
            let Some(bytes) = cur.early.remove(&id) else {
                break;
            };
            cur.on_the_way.pop_front();
            if !cur.as_before(&bytes) {
                tracing::info!("copy: the file is not the same any more; it starts again");
                self.received = self.received.saturating_sub(cur.done);
                self.reported = 0;
                if cur.start_over().is_err() {
                    self.abandon();
                    return Some(self.advance());
                }
                break;
            }
            if write_piece(&mut cur.file, &bytes).is_err() {
                self.abandon();
                return Some(self.advance());
            }
            cur.done += bytes.len() as u64;
            self.received += bytes.len() as u64;
            finished = match cur.size {
                Some(size) => cur.done >= size || bytes.is_empty(),
                None => (bytes.len() as u64) < u64::from(asked),
            };
            if finished {
                break;
            }
            if bytes.len() as u64 != u64::from(asked) {
                // A short answer before the end: ask again from where it
                // stopped (pieces already on the way are thrown away).
                cur.on_the_way.clear();
                cur.early.clear();
                cur.asked_to = cur.done;
            }
        }
        if finished {
            if let Some(cur) = self.current.take() {
                drop(cur.file);
                // Never replace a file that is already there.
                let dest = if cur.dest.exists() {
                    match (cur.dest.parent(), cur.dest.file_name()) {
                        (Some(parent), Some(name)) => unique_path(parent, &name.to_string_lossy()),
                        _ => cur.dest.clone(),
                    }
                } else {
                    cur.dest.clone()
                };
                if dest.exists() || std::fs::rename(&cur.part, &dest).is_err() {
                    let _ = std::fs::remove_file(&cur.part);
                }
            }
            return Some(self.advance());
        }
        let more = self.requests();
        (!more.is_empty()).then_some(Step::Request(more))
    }

    /// Progress to show, when it moved by at least 2 % since last time:
    /// `(percent, bytes received, total bytes)`.
    pub fn progress(&mut self) -> Option<(u8, u64, u64)> {
        if self.total_bytes == 0 {
            return None;
        }
        let pct = (u128::from(self.received) * 100 / u128::from(self.total_bytes)).min(100);
        let pct = u8::try_from(pct).unwrap_or(100);
        if pct >= self.reported.saturating_add(2) || (pct == 100 && self.reported < 100) {
            self.reported = pct;
            return Some((pct, self.received, self.total_bytes));
        }
        None
    }

    /// What is being copied.
    pub fn items(&self) -> &[RemoteItem] {
        &self.items
    }

    /// The connection is gone: keeps what is here, to go on later. `None`
    /// when it could not be told later whether these are the same files.
    fn pause(mut self, from: &str) -> Option<HalfCopy> {
        let known = |i: &RemoteItem| i.is_dir || (i.size.is_some() && i.modified.is_some());
        if !self.items.iter().all(known) {
            return None;
        }
        let cur = self.current.take()?;
        Some(HalfCopy {
            from: from.to_owned(),
            stopped: std::time::Instant::now(),
            left: Some(Left {
                index: cur.index,
                part: cur.part,
                dest: cur.dest,
                done: cur.done,
                items: std::mem::take(&mut self.items),
                dests: std::mem::take(&mut self.dests),
                top_level: std::mem::take(&mut self.top_level),
                total_bytes: self.total_bytes,
                received: self.received,
                in_use: self.in_use.take(),
            }),
        })
    }

    /// Goes on where [`Self::pause`] stopped. `None` (and the copy is
    /// deleted) if its unfinished file can't be used.
    fn go_on(mut half: HalfCopy, data_id: Option<u32>) -> Option<(Self, Step)> {
        let (file, done, expect) = half.left.as_ref().and_then(Left::reopen)?;
        let left = half.left.take()?;
        let mut r = Self {
            next: left.index + 1,
            received: left.received.saturating_sub(left.done - done),
            current: Some(Current {
                index: left.index,
                size: left.items.get(left.index).and_then(|i| i.size),
                part: left.part,
                dest: left.dest,
                file,
                done,
                asked_to: done,
                on_the_way: std::collections::VecDeque::new(),
                early: std::collections::HashMap::new(),
                expect,
            }),
            items: left.items,
            dests: left.dests,
            top_level: left.top_level,
            data_id,
            total_bytes: left.total_bytes,
            reported: 0,
            pace: Pace::new(),
            in_use: left.in_use,
        };
        let step = Step::Request(r.requests());
        Some((r, step))
    }

    /// Drops the file being received.
    fn abandon(&mut self) {
        if let Some(cur) = self.current.take() {
            drop(cur.file);
            let _ = std::fs::remove_file(&cur.part);
        }
    }

    /// Opens the next file (empty ones are written at once) or finishes.
    fn advance(&mut self) -> Step {
        while self.next < self.items.len() {
            let index = self.next;
            self.next += 1;
            let item = &self.items[index];
            let Some(dest) = self.dests[index].clone() else {
                continue;
            };
            if item.is_dir {
                continue;
            }
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if item.size == Some(0) {
                let _ = std::fs::write(&dest, []);
                continue;
            }
            let mut part = dest.clone().into_os_string();
            part.push(".part");
            let part = PathBuf::from(part);
            let Ok(file) = std::fs::File::create(&part) else {
                continue;
            };
            self.current = Some(Current {
                index,
                part,
                dest,
                file,
                done: 0,
                size: item.size,
                asked_to: 0,
                on_the_way: std::collections::VecDeque::new(),
                early: std::collections::HashMap::new(),
                expect: std::collections::VecDeque::new(),
            });
            return Step::Request(self.requests());
        }
        Step::Done(std::mem::take(&mut self.top_level))
    }

    /// Requests that keep the paced amount of the current file on the way
    /// (one piece at a time when its size is unknown).
    fn requests(&mut self) -> Vec<FileContentsRequest> {
        let data_id = self.data_id;
        let budget = self.pace.on_the_way;
        let piece = self.pace.piece();
        let Some(cur) = self.current.as_mut() else {
            return Vec::new();
        };
        let known = cur.size.is_some();
        let mut out = Vec::new();
        loop {
            let waiting: u64 = cur.on_the_way.iter().map(|&(_, n)| u64::from(n)).sum();
            let full = if known {
                cur.on_the_way.len() >= PIECES_ON_THE_WAY || waiting >= budget
            } else {
                !cur.on_the_way.is_empty()
            };
            if full {
                break;
            }
            let left = match cur.size {
                Some(size) => size.saturating_sub(cur.asked_to),
                None => u64::from(CHUNK),
            };
            if left == 0 {
                break;
            }
            let size = if known { piece } else { CHUNK };
            let asked = u32::try_from(left.min(u64::from(size))).unwrap_or(size);
            let stream_id = NEXT_STREAM.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            out.push(FileContentsRequest {
                stream_id,
                index: i32::try_from(cur.index).unwrap_or(0),
                flags: FileContentsFlags::RANGE,
                position: cur.asked_to,
                requested_size: asked,
                data_id,
            });
            cur.on_the_way.push_back((stream_id, asked));
            cur.asked_to += u64::from(asked);
        }
        out
    }
}

fn write_piece(file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    file.write_all(bytes)
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.abandon();
    }
}

/// How long finished files stay in the Received folder: time to paste them.
/// Only on Windows; elsewhere that folder is where the person finds them.
const KEEP_RECEIVED: Option<std::time::Duration> = if cfg!(windows) {
    Some(std::time::Duration::from_secs(60 * 60))
} else {
    None
};

/// A Received folder: how many copies are arriving there, when the last one
/// was over, and whether somebody waits to empty it.
struct Folder {
    dir: PathBuf,
    arriving: usize,
    over: std::time::Instant,
    timer: bool,
}

static FOLDERS: std::sync::Mutex<Vec<Folder>> = std::sync::Mutex::new(Vec::new());

/// Held while a copy arrives in a Received folder. The folder is emptied some
/// time after the last one was dropped.
pub struct InUse {
    dir: PathBuf,
    keep: Option<std::time::Duration>,
}

impl InUse {
    /// For the Received folder `dir`.
    #[must_use]
    pub fn received(dir: &Path) -> Self {
        Self::keeping(dir, KEEP_RECEIVED)
    }

    fn keeping(dir: &Path, keep: Option<std::time::Duration>) -> Self {
        if keep.is_some() {
            if let Ok(mut folders) = FOLDERS.lock() {
                match folders.iter_mut().find(|f| f.dir == dir) {
                    Some(f) => f.arriving += 1,
                    None => folders.push(Folder {
                        dir: dir.to_owned(),
                        arriving: 1,
                        over: std::time::Instant::now(),
                        timer: false,
                    }),
                }
            }
        }
        Self {
            dir: dir.to_owned(),
            keep,
        }
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        let Some(keep) = self.keep else { return };
        let Ok(mut folders) = FOLDERS.lock() else {
            return;
        };
        let Some(f) = folders.iter_mut().find(|f| f.dir == self.dir) else {
            return;
        };
        f.arriving = f.arriving.saturating_sub(1);
        f.over = std::time::Instant::now();
        if f.arriving > 0 || f.timer {
            return;
        }
        let dir = self.dir.clone();
        f.timer = std::thread::Builder::new()
            .name("received-files".to_owned())
            .spawn(move || empty_later(&dir, keep))
            .is_ok();
    }
}

/// Empties `dir` once nothing has arrived there for `keep`.
fn empty_later(dir: &Path, keep: std::time::Duration) {
    let mut wait = keep;
    loop {
        std::thread::sleep(wait);
        // (Locked while deleting: a new copy waits until that is done.)
        let Ok(mut folders) = FOLDERS.lock() else {
            return;
        };
        let Some(f) = folders.iter_mut().find(|f| f.dir == dir) else {
            return;
        };
        let since = f.over.elapsed();
        if f.arriving == 0 && since < keep {
            wait = keep - since;
            continue;
        }
        f.timer = false;
        if f.arriving == 0 {
            let removed = clear_received(dir);
            if removed > 0 {
                tracing::info!(removed, "copy: received files deleted, their time is over");
            }
        }
        // (Else the copy that arrives now starts the clock when it is over.)
        return;
    }
}

/// How long an unfinished copy is kept after the connection broke.
pub const KEEP_HALF: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// The end of an unfinished file that is compared before a copy goes on.
const COMPARE: u64 = 64 * 1024;
/// Files offered this soon after connecting are the last copy once more: too
/// soon for somebody to copy them anew.
const JUST_CONNECTED: std::time::Duration = std::time::Duration::from_secs(4);
/// A copy the other side stopped asking for this long before the connection
/// broke was given up there.
const GIVEN_UP: std::time::Duration = std::time::Duration::from_secs(120);

/// A copy that stopped half-way because the connection broke. Dropping it
/// deletes everything it had written.
struct HalfCopy {
    /// The computer it came from.
    from: String,
    stopped: std::time::Instant,
    /// `None` once it goes on.
    left: Option<Left>,
}

struct Left {
    items: Vec<RemoteItem>,
    dests: Vec<Option<PathBuf>>,
    top_level: Vec<PathBuf>,
    index: usize,
    part: PathBuf,
    dest: PathBuf,
    done: u64,
    total_bytes: u64,
    received: u64,
    in_use: Option<InUse>,
}

impl Left {
    /// Opens the unfinished file a little before its end, and gives what it
    /// held from there on.
    fn reopen(&self) -> Option<(std::fs::File, u64, std::collections::VecDeque<u8>)> {
        use std::io::{Read as _, Seek as _, SeekFrom};
        let mut file = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&self.part)
            .ok()?;
        if file.metadata().ok()?.len() < self.done {
            return None;
        }
        let from = self.done.saturating_sub(COMPARE);
        file.seek(SeekFrom::Start(from)).ok()?;
        let mut held = vec![0; usize::try_from(self.done - from).ok()?];
        file.read_exact(&mut held).ok()?;
        file.set_len(from).ok()?;
        file.seek(SeekFrom::Start(from)).ok()?;
        Some((file, from, held.into()))
    }
}

impl Drop for HalfCopy {
    fn drop(&mut self) {
        let Some(left) = self.left.take() else {
            return;
        };
        let _ = std::fs::remove_file(&left.part);
        // Files of it that were finished already: nobody was told of them.
        for path in left.top_level {
            let is_dir = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
            let _ = if is_dir {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
        }
    }
}

/// Remembers, from one connection to the next, a copy that was arriving.
#[derive(Default)]
pub struct Unfinished {
    half: Option<HalfCopy>,
    /// The last copy that is over (finished or cancelled), from whom, and
    /// when. The other side may not know and offer it again.
    over: Option<(Vec<RemoteItem>, String, std::time::Instant)>,
}

/// What [`Unfinished::begin`] made of an offer.
pub enum Begin {
    New(Receiver, Step),
    /// The rest of a copy that stopped half-way.
    Rest(Receiver, Step),
    /// Already finished or cancelled here.
    Over,
}

impl Unfinished {
    /// Files are offered by `from` (`None`: a computer that never goes on
    /// with a copy): goes on with the unfinished copy if it is the same one,
    /// else starts a new one, which replaces everything in `dir`. `connected`
    /// says since when this connection is there, for its first offer.
    pub fn begin(
        &mut self,
        items: Vec<RemoteItem>,
        data_id: Option<u32>,
        dir: &Path,
        from: Option<&str>,
        connected: Option<std::time::Instant>,
    ) -> Begin {
        let items: Vec<RemoteItem> = items.into_iter().take(MAX_ITEMS).collect();
        if let Some(from) = from {
            let again = self.over.as_ref().is_some_and(|(over, whose, when)| {
                *over == items && whose == from && when.elapsed() < KEEP_HALF + 2 * GIVEN_UP
            });
            if again && connected.is_some_and(|c| c.elapsed() < JUST_CONNECTED) {
                tracing::info!("copy: offered again, but it is already over here");
                return Begin::Over;
            }
        }
        self.over = None;
        if let Some(half) = self.half.take() {
            let same = from == Some(half.from.as_str())
                && half.stopped.elapsed() < KEEP_HALF
                && half.left.as_ref().is_some_and(|l| l.items == items);
            if same {
                if let Some((rx, step)) = Receiver::go_on(half, data_id) {
                    tracing::info!(
                        done = rx.received,
                        total = rx.total_bytes,
                        "copy: goes on after the connection broke"
                    );
                    return Begin::Rest(rx, step);
                }
            } else {
                tracing::info!("copy: the unfinished one is replaced by another");
                drop(half);
            }
        }
        let removed = clear_received(dir);
        if removed > 0 {
            tracing::info!(removed, "copy: cleared earlier received files");
        }
        let (rx, step) = Receiver::start(items, data_id, dir);
        Begin::New(rx, step)
    }

    /// The connection broke while `rx` was receiving from `from`.
    pub fn keep(&mut self, rx: Receiver, from: &str) {
        let (done, total) = (rx.received, rx.total_bytes);
        self.half = rx.pause(from);
        if self.half.is_some() {
            tracing::info!(done, total, "copy: stopped half-way, kept to go on later");
        }
    }

    /// The copy of these files is over: finished, or cancelled here.
    pub fn over(&mut self, items: Vec<RemoteItem>, from: &str) {
        self.over = Some((items, from.to_owned(), std::time::Instant::now()));
    }

    /// Cancels the unfinished copy, if there is one.
    pub fn cancel(&mut self) -> bool {
        let Some(half) = self.half.take() else {
            return false;
        };
        if let Some(left) = &half.left {
            self.over(left.items.clone(), &half.from);
        }
        true
    }

    /// Whether an unfinished copy waits.
    pub fn waits(&self) -> bool {
        self.half.is_some()
    }

    /// Deletes an unfinished copy nobody came back for.
    fn tidy(&mut self) {
        if self
            .half
            .as_ref()
            .is_some_and(|h| h.stopped.elapsed() >= KEEP_HALF)
        {
            tracing::info!("copy: the unfinished one is deleted, nobody came back for it");
            self.half = None;
        }
    }
}

/// [`Unfinished::keep`], and deletes it after [`KEEP_HALF`].
pub fn keep_for_a_while(
    unfinished: &std::sync::Arc<std::sync::Mutex<Unfinished>>,
    rx: Receiver,
    from: &str,
) {
    let Ok(mut u) = unfinished.lock() else { return };
    u.keep(rx, from);
    if !u.waits() {
        return;
    }
    let later = std::sync::Arc::clone(unfinished);
    let timer = std::thread::Builder::new()
        .name("half-copy".to_owned())
        .spawn(move || {
            std::thread::sleep(KEEP_HALF + std::time::Duration::from_secs(1));
            if let Ok(mut u) = later.lock() {
                u.tidy();
            }
        });
    if timer.is_err() {
        // Nobody would delete it.
        u.half = None;
    }
}

/// Files this side was sending when the connection broke.
pub struct HalfSent {
    /// The computer they went to.
    to: String,
    paths: Vec<PathBuf>,
    progress: SendProgress,
    stopped: std::time::Instant,
}

impl HalfSent {
    /// `None` if the other side had them all, or had given up.
    pub fn of(paths: &[PathBuf], progress: &SendProgress, to: &str) -> Option<Self> {
        progress.stopped_half_way().then(|| Self {
            to: to.to_owned(),
            paths: paths.to_vec(),
            progress: progress.clone(),
            stopped: std::time::Instant::now(),
        })
    }

    /// Connected to `to` again: what to offer once more, and how far it had
    /// got.
    pub fn again(self, to: &str) -> Option<(Vec<PathBuf>, SendProgress)> {
        (self.to == to && self.stopped.elapsed() < KEEP_HALF).then_some((self.paths, self.progress))
    }
}

/// Answers a request for a piece (or the size) of an offered file. `None`
/// means "send an error" (unknown index, a folder, or unreadable).
pub fn answer(offered: &[Outgoing], request: &FileContentsRequest) -> Option<FileContentsAnswer> {
    let item = usize::try_from(request.index)
        .ok()
        .and_then(|i| offered.get(i))?;
    if item.is_dir {
        return None;
    }
    if request.flags.contains(FileContentsFlags::SIZE) {
        return Some(FileContentsAnswer::Size(item.size));
    }
    read_range(
        &item.path,
        request.position,
        u64::from(request.requested_size),
    )
    .map(FileContentsAnswer::Data)
}

/// See [`answer`].
#[derive(Debug, PartialEq, Eq)]
pub enum FileContentsAnswer {
    Size(u64),
    Data(Vec<u8>),
}

/// A file piece the other side asked for and its answer, ready to send.
pub type ReadPiece = (FileContentsRequest, Option<FileContentsAnswer>);

/// Reads the pieces the other side asks for on a helper thread, in the order
/// they were asked for, so a slow disk never holds up the session and its
/// pictures. The file stays open between pieces.
pub struct PieceReader {
    ask: Option<std::sync::mpsc::Sender<(std::sync::Arc<Vec<Outgoing>>, FileContentsRequest)>>,
    done: std::sync::mpsc::Receiver<ReadPiece>,
    done_tx: std::sync::mpsc::Sender<ReadPiece>,
    /// Asked for and not yet taken with [`PieceReader::ready`].
    waiting: usize,
}

impl Default for PieceReader {
    fn default() -> Self {
        let (done_tx, done) = std::sync::mpsc::channel();
        Self {
            ask: None,
            done,
            done_tx,
            waiting: 0,
        }
    }
}

impl PieceReader {
    /// Starts reading the piece `request` asks for from `offered`.
    pub fn ask(&mut self, offered: std::sync::Arc<Vec<Outgoing>>, request: FileContentsRequest) {
        self.waiting += 1;
        if self.ask.is_none() {
            self.ask = self.start();
        }
        let job = (offered, request);
        let job = match &self.ask {
            Some(tx) => match tx.send(job) {
                Ok(()) => return,
                Err(std::sync::mpsc::SendError(job)) => job,
            },
            None => job,
        };
        // No helper thread: read it here.
        let answer = answer(&job.0, &job.1);
        let _ = self.done_tx.send((job.1, answer));
    }

    /// The pieces read so far, in the order they were asked for.
    pub fn ready(&mut self) -> Vec<ReadPiece> {
        let pieces: Vec<ReadPiece> = self.done.try_iter().collect();
        self.waiting = self.waiting.saturating_sub(pieces.len());
        pieces
    }

    /// Pieces asked for and not yet taken.
    pub fn waiting(&self) -> usize {
        self.waiting
    }

    fn start(
        &self,
    ) -> Option<std::sync::mpsc::Sender<(std::sync::Arc<Vec<Outgoing>>, FileContentsRequest)>> {
        let (tx, rx) =
            std::sync::mpsc::channel::<(std::sync::Arc<Vec<Outgoing>>, FileContentsRequest)>();
        let done = self.done_tx.clone();
        std::thread::Builder::new()
            .name("file-pieces".to_owned())
            .spawn(move || {
                let mut open = OpenFile::default();
                for (offered, request) in rx {
                    let answer = open.answer(&offered, &request);
                    if done.send((request, answer)).is_err() {
                        break;
                    }
                }
            })
            .ok()
            .map(|_| tx)
    }
}

/// The file the last piece came from, kept open for the next piece.
#[derive(Default)]
pub struct OpenFile {
    file: Option<(PathBuf, std::fs::File)>,
}

impl OpenFile {
    /// Like [`answer`], reading from the file kept open where it can.
    pub fn answer(
        &mut self,
        offered: &[Outgoing],
        request: &FileContentsRequest,
    ) -> Option<FileContentsAnswer> {
        use std::io::{Read, Seek, SeekFrom};
        let item = usize::try_from(request.index)
            .ok()
            .and_then(|i| offered.get(i))?;
        if item.is_dir || request.flags.contains(FileContentsFlags::SIZE) {
            return answer(offered, request);
        }
        if self.file.as_ref().is_none_or(|(p, _)| *p != item.path) {
            self.file = std::fs::File::open(&item.path)
                .ok()
                .map(|f| (item.path.clone(), f));
        }
        let read = self.file.as_mut().and_then(|(_, f)| {
            f.seek(SeekFrom::Start(request.position)).ok()?;
            let cap = u64::from(request.requested_size).min(MAX_SERVE);
            let mut buf = vec![0u8; usize::try_from(cap).ok()?];
            let mut got = 0usize;
            while got < buf.len() {
                match f.read(&mut buf[got..]) {
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(_) => return None,
                }
            }
            buf.truncate(got);
            Some(buf)
        });
        if read.is_none() {
            self.file = None;
        }
        read.map(FileContentsAnswer::Data)
    }
}

/// How far the host has got copying files this device offered (it pulls each
/// file in pieces, so this device only sees the requests). Reports every couple
/// of percent, like receiving does.
#[derive(Debug, Default, Clone)]
pub struct SendProgress {
    /// Size of each offered file (0 for folders), by offer index.
    sizes: Vec<u64>,
    total: u64,
    /// Furthest byte of each file the host has taken so far.
    taken: Vec<u64>,
    reported: Option<u8>,
    /// When the last piece was taken.
    last: Option<std::time::Instant>,
}

impl SendProgress {
    pub fn new(offered: &[Outgoing]) -> Self {
        let sizes: Vec<u64> = offered
            .iter()
            .map(|o| if o.is_dir { 0 } else { o.size })
            .collect();
        Self {
            total: sizes.iter().sum(),
            taken: vec![0; sizes.len()],
            sizes,
            reported: None,
            last: None,
        }
    }

    /// The same files are offered again after a break: goes on counting.
    pub fn go_on_from(&mut self, before: Self) {
        if before.sizes == self.sizes {
            *self = before;
        }
    }

    /// The connection broke now: whether the other side may still miss
    /// something. The last pieces may have been lost on the way.
    fn stopped_half_way(&self) -> bool {
        self.total > 0
            && self.reported.is_some()
            && self.last.is_some_and(|t| t.elapsed() < GIVEN_UP)
    }

    /// Whether the host has started taking the files and not finished yet.
    pub fn in_progress(&self) -> bool {
        matches!(self.reported, Some(p) if p < 100)
    }

    /// The host took `len` bytes of file `index` from `position`. Returns
    /// `(percent, done, total)` when it is worth showing. A paste that starts
    /// again after a finished one (the host pastes a second time) starts over.
    pub fn on_piece(&mut self, index: usize, position: u64, len: u64) -> Option<(u8, u64, u64)> {
        if self.total == 0 || index >= self.sizes.len() {
            return None;
        }
        if self.reported == Some(100) && position == 0 {
            self.taken.iter_mut().for_each(|t| *t = 0);
            self.reported = None;
        }
        self.last = Some(std::time::Instant::now());
        let end = position.saturating_add(len).min(self.sizes[index]);
        if end > self.taken[index] {
            self.taken[index] = end;
        }
        let done: u64 = self.taken.iter().sum();
        let pct = (u128::from(done) * 100 / u128::from(self.total)).min(100);
        let pct = u8::try_from(pct).unwrap_or(100);
        let due = match self.reported {
            None => true,
            Some(last) => pct >= last.saturating_add(2) || (pct == 100 && last < 100),
        };
        if due {
            self.reported = Some(pct);
            return Some((pct, done, self.total));
        }
        None
    }
}

/// Size of the DROPFILES header that starts a CF_HDROP block.
const DROPFILES_HEADER: usize = 20;

/// Builds a CF_HDROP block: the DROPFILES header (file list right after it,
/// wide characters) and the paths, each NUL-terminated, then a final NUL.
pub fn build_dropfiles(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DROPFILES_HEADER + 64 * paths.len());
    out.extend_from_slice(&(DROPFILES_HEADER as u32).to_le_bytes()); // pFiles
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0i32.to_le_bytes()); // fNC
    out.extend_from_slice(&1i32.to_le_bytes()); // fWide
    for p in paths {
        for u in p.to_string_lossy().encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }
    out.extend_from_slice(&[0, 0]);
    out
}

/// Reads the paths from a CF_HDROP block (wide or ANSI), at most `max`.
/// Damaged blocks give the paths read so far.
pub fn parse_dropfiles(bytes: &[u8], max: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if bytes.len() < DROPFILES_HEADER {
        return out;
    }
    let field = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let start = usize::try_from(field(0)).unwrap_or(usize::MAX);
    let wide = field(16) != 0;
    let Some(list) = bytes.get(start..) else {
        return out;
    };
    if wide {
        let units: Vec<u16> = list
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        for name in units.split(|&u| u == 0) {
            if name.is_empty() || out.len() >= max {
                break;
            }
            if let Ok(s) = String::from_utf16(name) {
                out.push(PathBuf::from(s));
            }
        }
    } else {
        for name in list.split(|&b| b == 0) {
            if name.is_empty() || out.len() >= max {
                break;
            }
            out.push(PathBuf::from(String::from_utf8_lossy(name).into_owned()));
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Sends `paths` through offer → receiver → answers, like the two sides
    /// would over the connection, into `dst`. Returns the top-level results.
    fn transfer(paths: &[PathBuf], dst: &Path) -> Vec<PathBuf> {
        let offered = offer(paths);
        let items = offered
            .iter()
            .map(|o| RemoteItem::from_descriptor(&o.descriptor))
            .collect();
        let (mut rx, step) = Receiver::start(items, Some(7), dst);
        let mut queue = std::collections::VecDeque::new();
        let take =
            |step: Step, queue: &mut std::collections::VecDeque<FileContentsRequest>| match step {
                Step::Done(top) => Some(top),
                Step::Request(reqs) => {
                    assert!(reqs.len() <= PIECES_ON_THE_WAY);
                    queue.extend(reqs);
                    None
                }
            };
        if let Some(top) = take(step, &mut queue) {
            return top;
        }
        let mut rounds = 0;
        // The other side answers in the order it was asked.
        while let Some(req) = queue.pop_front() {
            assert_eq!(req.data_id, Some(7));
            assert!(req.requested_size <= CHUNK);
            let data = match answer(&offered, &req) {
                Some(FileContentsAnswer::Data(d)) => Some(d),
                _ => None,
            };
            if let Some(step) = rx.on_data(req.stream_id, data.as_deref()) {
                if let Some(top) = take(step, &mut queue) {
                    return top;
                }
            }
            rounds += 1;
            assert!(rounds < 1000, "transfer did not finish");
        }
        panic!("transfer stopped without finishing");
    }

    fn offered(sizes: &[u64]) -> Vec<Outgoing> {
        sizes
            .iter()
            .map(|&size| Outgoing {
                descriptor: FileDescriptor::new("x"),
                path: PathBuf::from("x"),
                size,
                is_dir: false,
            })
            .collect()
    }

    #[test]
    fn pieces_read_on_the_helper_thread_match_and_keep_their_order() {
        let dir = tempfile::tempdir().expect("dir");
        let a = dir.path().join("a.bin");
        let b = dir.path().join("b.bin");
        let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&a, &bytes).expect("a");
        std::fs::write(&b, b"small").expect("b");
        let offered = std::sync::Arc::new(offer(&[a, b]));
        let request =
            |stream_id: u32, index: i32, position: u64, size: u32, flags| FileContentsRequest {
                stream_id,
                index,
                flags,
                position,
                requested_size: size,
                data_id: None,
            };
        let asked = vec![
            request(1, 0, 0, 0, FileContentsFlags::SIZE),
            request(2, 0, 0, CHUNK, FileContentsFlags::RANGE),
            request(3, 0, u64::from(CHUNK), CHUNK, FileContentsFlags::RANGE),
            request(4, 1, 0, CHUNK, FileContentsFlags::RANGE),
            request(5, 0, 2 * u64::from(CHUNK), CHUNK, FileContentsFlags::RANGE),
            request(6, 9, 0, CHUNK, FileContentsFlags::RANGE),
        ];
        let mut reader = PieceReader::default();
        for r in &asked {
            reader.ask(std::sync::Arc::clone(&offered), r.clone());
        }
        let mut got = Vec::new();
        let started = std::time::Instant::now();
        while got.len() < asked.len() {
            got.extend(reader.ready());
            assert!(started.elapsed().as_secs() < 10, "pieces never came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(reader.waiting(), 0);
        for (r, (back, answered)) in asked.iter().zip(got) {
            assert_eq!(*r, back, "same order as asked");
            assert_eq!(
                answered,
                answer(&offered, r),
                "same answer as a direct read"
            );
        }
        // Nothing asked: nothing to send.
        assert!(PieceReader::default().ready().is_empty());
    }

    #[test]
    fn sending_progress_counts_what_the_host_took() {
        let mut p = SendProgress::new(&offered(&[100, 100]));
        assert_eq!(p.on_piece(0, 0, 50), Some((25, 50, 200)));
        // Less than 2 % more: not reported.
        assert_eq!(p.on_piece(0, 50, 2), None);
        assert_eq!(p.on_piece(0, 52, 48), Some((50, 100, 200)));
        // The same piece again does not count twice.
        assert_eq!(p.on_piece(0, 0, 100), None);
        assert_eq!(p.on_piece(1, 0, 100), Some((100, 200, 200)));
    }

    #[test]
    fn sending_is_in_progress_only_between_start_and_finish() {
        let files = offered(&[1000]);
        let mut p = SendProgress::new(&files);
        assert!(!p.in_progress(), "nothing taken yet");
        p.on_piece(0, 0, 400);
        assert!(p.in_progress());
        p.on_piece(0, 400, 600);
        assert!(!p.in_progress(), "finished");
        assert!(!SendProgress::new(&[]).in_progress());
    }

    #[test]
    fn a_second_paste_starts_the_progress_again() {
        let mut p = SendProgress::new(&offered(&[10]));
        assert_eq!(p.on_piece(0, 0, 10), Some((100, 10, 10)));
        assert_eq!(p.on_piece(0, 0, 5), Some((50, 5, 10)));
    }

    #[test]
    fn sending_progress_ignores_bad_indexes_and_empty_offers() {
        let mut p = SendProgress::new(&offered(&[10]));
        assert_eq!(p.on_piece(5, 0, 10), None);
        let mut empty = SendProgress::new(&offered(&[0]));
        assert_eq!(empty.on_piece(0, 0, 0), None);
    }

    #[test]
    fn copies_folders_and_big_files_in_pieces() {
        let src = tempfile_dir("src");
        let dst = tempfile_dir("dst");
        let proj = src.join("Proj");
        std::fs::create_dir_all(proj.join("sub").join("deeper")).expect("dirs");
        std::fs::write(proj.join("sub").join("a.txt"), b"hello").expect("a");
        std::fs::write(proj.join("empty.txt"), b"").expect("empty");
        let big: Vec<u8> = (0..(10 * 1024 * 1024 + 123u32))
            .map(|i| (i % 251) as u8)
            .collect();
        std::fs::write(proj.join("big.bin"), &big).expect("big");
        let zip: Vec<u8> = (0..(5 * 1024 * 1024u32)).map(|i| (i % 13) as u8).collect();
        std::fs::write(src.join("single.zip"), &zip).expect("zip");

        let top = transfer(&[proj.clone(), src.join("single.zip")], &dst);
        assert_eq!(top, vec![dst.join("Proj"), dst.join("single.zip")]);
        assert_eq!(
            std::fs::read(dst.join("Proj/sub/a.txt")).expect("a"),
            b"hello"
        );
        assert_eq!(
            std::fs::read(dst.join("Proj/empty.txt")).expect("e").len(),
            0
        );
        assert_eq!(std::fs::read(dst.join("Proj/big.bin")).expect("big"), big);
        assert_eq!(std::fs::read(dst.join("single.zip")).expect("zip"), zip);
        assert!(dst.join("Proj/sub/deeper").is_dir(), "empty folders too");
        let leftovers = walk(&dst)
            .into_iter()
            .filter(|p| p.to_string_lossy().ends_with(".part"));
        assert_eq!(leftovers.count(), 0);

        // The same copy again does not overwrite: "Proj (1)".
        let again = transfer(&[proj], &dst);
        assert_eq!(again, vec![dst.join("Proj (1)")]);
        let _ = std::fs::remove_dir_all(src);
        let _ = std::fs::remove_dir_all(dst);
    }

    #[test]
    fn unsafe_names_from_the_other_side_are_skipped() {
        let dst = tempfile_dir("unsafe");
        let items = vec![
            RemoteItem {
                name: "..".into(),
                relative_path: None,
                size: Some(1),
                is_dir: false,
                modified: None,
            },
            RemoteItem {
                name: "x".into(),
                relative_path: Some("ok\\..".into()),
                size: Some(1),
                is_dir: false,
                modified: None,
            },
            RemoteItem {
                name: "CON".into(),
                relative_path: None,
                size: Some(1),
                is_dir: false,
                modified: None,
            },
        ];
        let (_rx, step) = Receiver::start(items, None, &dst);
        assert_eq!(step, Step::Done(Vec::new()));
        let _ = std::fs::remove_dir_all(dst);
    }

    #[test]
    fn a_failed_piece_skips_that_file_and_cleans_up() {
        let dst = tempfile_dir("fail");
        let items = vec![
            RemoteItem {
                name: "a.bin".into(),
                relative_path: None,
                size: Some(10),
                is_dir: false,
                modified: None,
            },
            RemoteItem {
                name: "b.bin".into(),
                relative_path: None,
                size: Some(3),
                is_dir: false,
                modified: None,
            },
        ];
        let (mut rx, step) = Receiver::start(items, None, &dst);
        let Step::Request(first) = step else {
            panic!("expected a request")
        };
        let step = rx.on_data(first[0].stream_id, None).expect("ours");
        let Step::Request(second) = step else {
            panic!("expected the next file")
        };
        assert_eq!(second[0].index, 1);
        let step = rx.on_data(second[0].stream_id, Some(b"xyz")).expect("ours");
        assert_eq!(step, Step::Done(vec![dst.join("a.bin"), dst.join("b.bin")]));
        assert!(!dst.join("a.bin").exists() && !dst.join("a.bin.part").exists());
        assert_eq!(std::fs::read(dst.join("b.bin")).expect("b"), b"xyz");
        let _ = std::fs::remove_dir_all(dst);
    }

    #[test]
    fn several_pieces_are_asked_for_at_once_and_written_in_order() {
        let dst = tempfile_dir("window");
        let unit = u64::from(Pace::new().piece());
        let size = unit * 5 + 10;
        let items = vec![RemoteItem {
            name: "big.bin".into(),
            relative_path: None,
            size: Some(size),
            is_dir: false,
            modified: None,
        }];
        let (mut rx, step) = Receiver::start(items, None, &dst);
        let Step::Request(reqs) = step else {
            panic!("expected requests")
        };
        assert_eq!(reqs.len(), 2, "two pieces on the way at the start");
        let piece = |r: &FileContentsRequest| {
            let fill = u8::try_from(r.position / unit).expect("small");
            vec![fill; usize::try_from(r.requested_size).expect("fits")]
        };
        // The second piece arrives first: nothing new is asked for yet.
        assert_eq!(rx.on_data(reqs[1].stream_id, Some(&piece(&reqs[1]))), None);
        // An answer that is not ours is ignored.
        assert_eq!(rx.on_data(u32::MAX, Some(b"zz")), None);
        // The first piece: both are written, more are asked for.
        let Some(Step::Request(more)) = rx.on_data(reqs[0].stream_id, Some(&piece(&reqs[0])))
        else {
            panic!("expected more requests")
        };
        let mut queue: std::collections::VecDeque<FileContentsRequest> = more.into();
        let mut last = None;
        while let Some(r) = queue.pop_front() {
            assert!(r.requested_size <= CHUNK);
            match rx.on_data(r.stream_id, Some(&piece(&r))) {
                Some(Step::Request(next)) => queue.extend(next),
                other => last = other,
            }
        }
        assert_eq!(last, Some(Step::Done(vec![dst.join("big.bin")])));
        let written = std::fs::read(dst.join("big.bin")).expect("file");
        assert_eq!(written.len() as u64, size);
        for (i, chunk) in written
            .chunks(usize::try_from(unit).expect("fits"))
            .enumerate()
        {
            assert!(
                chunk.iter().all(|&b| usize::from(b) == i),
                "piece {i} out of place"
            );
        }
        let _ = std::fs::remove_dir_all(dst);
    }

    /// Answers `step` from `offered` until `stop` pieces were taken (true) or
    /// the copy is done (the top-level results).
    fn feed(
        rx: &mut Receiver,
        step: Step,
        offered: &[Outgoing],
        stop: usize,
    ) -> Option<Vec<PathBuf>> {
        let mut queue = std::collections::VecDeque::new();
        let mut next = Some(step);
        let mut taken = 0;
        loop {
            match next {
                Some(Step::Done(top)) => return Some(top),
                Some(Step::Request(reqs)) => queue.extend(reqs),
                None => {}
            }
            if taken == stop {
                return None;
            }
            taken += 1;
            let r = queue.pop_front().expect("something asked for");
            let Some(FileContentsAnswer::Data(d)) = answer(offered, &r) else {
                panic!("no answer")
            };
            next = rx.on_data(r.stream_id, Some(&d));
        }
    }

    fn list(offered: &[Outgoing]) -> Vec<RemoteItem> {
        offered
            .iter()
            .map(|o| RemoteItem::from_descriptor(&o.descriptor))
            .collect()
    }

    /// Two files, the second one half copied from "pc" when the line breaks.
    fn broken(tag: &str) -> (PathBuf, PathBuf, Vec<u8>, Unfinished) {
        let (src, dst) = (
            tempfile_dir(&format!("{tag}-src")),
            tempfile_dir(&format!("{tag}-dst")),
        );
        let big: Vec<u8> = (0..1_500_000u32)
            .map(|i| (i.wrapping_mul(i) % 251) as u8)
            .collect();
        std::fs::create_dir_all(src.join("P")).expect("dir");
        std::fs::write(src.join("P/a.txt"), b"first").expect("a");
        std::fs::write(src.join("P/b.bin"), &big).expect("b");
        let offered = offer(&[src.join("P")]);
        let mut u = Unfinished::default();
        let Begin::New(mut rx, step) = u.begin(list(&offered), None, &dst, Some("pc"), None) else {
            panic!("nothing to go on with yet")
        };
        assert_eq!(feed(&mut rx, step, &offered, 9), None);
        assert!(rx.received > 300_000, "{}", rx.received);
        u.keep(rx, "pc");
        assert!(u.waits());
        (src, dst, big, u)
    }

    fn position(step: &Step) -> u64 {
        match step {
            Step::Request(r) => r[0].position,
            Step::Done(_) => panic!("already done"),
        }
    }

    #[test]
    fn a_broken_copy_goes_on_where_it_stopped() {
        let (src, dst, big, mut u) = broken("rest");
        let offered = offer(&[src.join("P")]);
        let now = Some(std::time::Instant::now());
        // The line breaks a second time soon after, while it still compares.
        let Begin::Rest(mut rx, step) = u.begin(list(&offered), None, &dst, Some("pc"), now) else {
            panic!("did not go on")
        };
        let from = position(&step);
        assert!(from > 200_000, "went back to {from}");
        assert_eq!(feed(&mut rx, step, &offered, 0), None);
        u.keep(rx, "pc");
        let Begin::Rest(mut rx, step) = u.begin(list(&offered), None, &dst, Some("pc"), now) else {
            panic!("did not go on again")
        };
        assert!(position(&step) + COMPARE >= from);
        let top = feed(&mut rx, step, &offered, usize::MAX).expect("done");
        assert_eq!(top, [dst.join("P")]);
        assert_eq!(rx.received, big.len() as u64 + 5);
        assert_eq!(std::fs::read(dst.join("P/a.txt")).expect("a"), b"first");
        assert_eq!(std::fs::read(dst.join("P/b.bin")).expect("b"), big);
        assert_eq!(walk(&dst).len(), 3, "nothing else is left");

        // The sender may not know that all of it arrived.
        let items = rx.items().to_vec();
        drop(rx);
        u.over(items, "pc");
        assert!(matches!(
            u.begin(list(&offered), None, &dst, Some("pc"), now),
            Begin::Over
        ));
        assert!(dst.join("P/b.bin").exists());
        // Copied again on purpose, later in the connection: a new copy.
        let long_ago = std::time::Instant::now().checked_sub(JUST_CONNECTED * 2);
        assert!(matches!(
            u.begin(list(&offered), None, &dst, Some("pc"), long_ago),
            Begin::New(..)
        ));
    }

    #[test]
    fn a_changed_file_or_another_computer_starts_again() {
        let (src, dst, big, mut u) = broken("changed");
        let mut other = list(&offer(&[src.join("P")]));
        other[2].modified = other[2].modified.map(|t| t + 1);
        assert!(matches!(
            u.begin(other, None, &dst, Some("pc"), None),
            Begin::New(..)
        ));
        let (src2, dst2, _, mut u) = broken("elsewhere");
        let offered = offer(&[src2.join("P")]);
        let Begin::New(rx, step) = u.begin(list(&offered), None, &dst2, Some("laptop"), None)
        else {
            panic!("went on with another computer's file")
        };
        assert_eq!(position(&step), 0);
        drop(rx);

        // Name, size and time are the same, but not what is in it.
        let (src3, dst3, _, mut u) = broken("inside");
        let wrong: Vec<u8> = big.iter().map(|b| b ^ 1).collect();
        let offered = offer(&[src3.join("P")]);
        std::fs::write(src3.join("P/b.bin"), &wrong).expect("b");
        let Begin::Rest(mut rx, step) = u.begin(list(&offered), None, &dst3, Some("pc"), None)
        else {
            panic!("not the same list")
        };
        feed(&mut rx, step, &offered, usize::MAX).expect("done");
        assert_eq!(std::fs::read(dst3.join("P/b.bin")).expect("b"), wrong);
        assert_eq!(rx.received, big.len() as u64 + 5);
    }

    #[test]
    fn a_broken_copy_can_be_cancelled_and_is_not_kept_for_ever() {
        let (src, dst, _, mut u) = broken("cancel");
        assert!(u.cancel());
        assert!(walk(&dst).is_empty(), "everything of it is deleted");
        assert!(!u.cancel());
        let items = list(&offer(&[src.join("P")]));
        let now = Some(std::time::Instant::now());
        assert!(matches!(
            u.begin(items, None, &dst, Some("pc"), now),
            Begin::Over
        ));

        let (_, dst, _, mut u) = broken("old");
        u.tidy();
        assert!(u.waits(), "too early");
        let Some(before) = std::time::Instant::now().checked_sub(KEEP_HALF) else {
            return; // this computer was started only just now
        };
        u.half.as_mut().expect("half").stopped = before;
        u.tidy();
        assert!(!u.waits() && walk(&dst).is_empty());
    }

    #[test]
    fn files_are_offered_again_only_if_some_may_be_missing() {
        let paths = [PathBuf::from("x")];
        let mut p = SendProgress::new(&offered(&[100, 100]));
        assert!(HalfSent::of(&paths, &p, "pc").is_none(), "never started");
        p.on_piece(0, 0, 100);
        let half = HalfSent::of(&paths, &p, "pc").expect("half sent");
        assert!(half.again("laptop").is_none());
        let (again, before) = HalfSent::of(&paths, &p, "pc")
            .and_then(|h| h.again("pc"))
            .expect("again");
        assert_eq!(again, paths);
        let mut next = SendProgress::new(&offered(&[100, 100]));
        next.go_on_from(before);
        assert!(next.in_progress());
        assert_eq!(next.on_piece(1, 0, 100), Some((100, 200, 200)));
        // The last piece may not have arrived.
        assert!(HalfSent::of(&paths, &next, "pc").is_some());
        // Other files meanwhile: counts from the start.
        let mut other = SendProgress::new(&offered(&[7]));
        other.go_on_from(next.clone());
        assert!(!other.in_progress());
        next.last = std::time::Instant::now().checked_sub(GIVEN_UP);
        assert!(HalfSent::of(&paths, &next, "pc").is_none(), "given up");
    }

    #[test]
    fn a_slow_line_keeps_little_file_data_on_the_way() {
        // About 1 Mbit/s: 125 KB a second.
        let mut pace = Pace::new();
        let t = std::time::Instant::now();
        for i in 1..=20u64 {
            pace.arrived(12_500, t + std::time::Duration::from_millis(i * 100));
        }
        assert_eq!(pace.on_the_way, MIN_ON_THE_WAY);
        // Each answer is small, so a video confirmation never waits long.
        assert!(u64::from(pace.piece()) <= MIN_ON_THE_WAY / 2);
    }

    #[test]
    fn a_fast_line_keeps_the_most_on_the_way() {
        // About 100 Mbit/s.
        let mut pace = Pace::new();
        let t = std::time::Instant::now();
        for i in 1..=40u64 {
            pace.arrived(1_250_000, t + std::time::Duration::from_millis(i * 100));
        }
        assert_eq!(pace.on_the_way, MAX_ON_THE_WAY);
        assert_eq!(pace.piece(), CHUNK);
    }

    fn tempfile_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cd-xfer-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        d
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    out.extend(walk(&p));
                }
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn file_lists_round_trip() {
        let paths = vec![
            PathBuf::from(r"C:\Users\me\Report é.pdf"),
            PathBuf::from(r"D:\data\b.xlsx"),
        ];
        let block = build_dropfiles(&paths);
        assert_eq!(parse_dropfiles(&block, 100), paths);
        assert_eq!(parse_dropfiles(&block, 1), paths[..1].to_vec());
        assert!(parse_dropfiles(&block[..10], 100).is_empty());
    }

    #[test]
    fn reads_ansi_file_lists() {
        let mut block = vec![0u8; 20];
        block[0] = 20; // pFiles
        block.extend_from_slice(b"C:\\a.txt\0C:\\b.txt\0\0");
        assert_eq!(
            parse_dropfiles(&block, 100),
            vec![PathBuf::from("C:\\a.txt"), PathBuf::from("C:\\b.txt")]
        );
    }

    #[test]
    fn rejects_unsafe_names() {
        assert_eq!(safe_file_name("notes.txt").as_deref(), Some("notes.txt"));
        assert_eq!(
            safe_file_name(r"C:\secret\pay.xlsx").as_deref(),
            Some("pay.xlsx")
        );
        assert_eq!(safe_file_name("a/b/c.pdf").as_deref(), Some("c.pdf"));
        assert_eq!(safe_file_name(".."), None);
        assert_eq!(safe_file_name(""), None);
        assert_eq!(safe_file_name("   "), None);
        assert_eq!(safe_file_name("CON"), None);
        assert_eq!(safe_file_name("a\u{0007}b"), None);
        // A drive letter without a slash would point outside the folder.
        assert_eq!(safe_file_name("C:evil.dll"), None);
        assert_eq!(safe_file_name(r"x\C:evil.dll"), None);
        assert_eq!(safe_file_name("file.txt:stream"), None);
        assert_eq!(safe_file_name("a?b"), None);
        assert_eq!(safe_file_name("trailing."), None);
        assert_eq!(safe_file_name(&"a".repeat(256)), None);
        assert_eq!(safe_file_name(&"a".repeat(255)).map(|n| n.len()), Some(255));
        // A right-to-left override would show "invoice\u{202E}fdp.exe" as
        // "invoiceexe.pdf".
        assert_eq!(safe_file_name("invoice\u{202E}fdp.exe"), None);
        assert_eq!(safe_file_name("a\u{2067}b.txt"), None);
        assert_eq!(safe_file_name("a\u{200F}b.txt"), None);
        // Ordinary non-English names are still fine.
        assert_eq!(safe_file_name("رسالة.txt").as_deref(), Some("رسالة.txt"));
        assert_eq!(safe_file_name("Résumé.pdf").as_deref(), Some("Résumé.pdf"));
    }

    #[test]
    fn received_paths_stay_inside_the_folder() {
        let dir = Path::new("received");
        assert!(stays_inside(dir, &dir.join("a").join("b.txt")));
        assert!(!stays_inside(dir, &dir.join("..").join("b.txt")));
        assert!(!stays_inside(dir, Path::new("elsewhere/b.txt")));
    }

    #[test]
    fn received_files_go_some_time_after_the_last_copy() {
        use std::time::Duration;
        let tmp = tempfile::tempdir().expect("dir");
        let dir = tmp.path().join("Received");
        std::fs::create_dir(&dir).expect("dir");
        let file = dir.join("a.txt");
        let keep = Some(Duration::from_millis(400));
        let sleep = |ms| std::thread::sleep(Duration::from_millis(ms));

        // Not while a copy arrives, however long that takes.
        let first = InUse::keeping(&dir, keep);
        std::fs::write(&file, "a").expect("write");
        sleep(600);
        assert!(file.exists());
        drop(first);
        // Another copy in between: the time starts again after it.
        sleep(250);
        drop(InUse::keeping(&dir, keep));
        sleep(250);
        assert!(file.exists(), "too early");
        sleep(500);
        assert!(!file.exists(), "still there");
        assert!(dir.exists(), "the folder itself stays");

        // And again for the next one.
        std::fs::write(&file, "b").expect("write");
        drop(InUse::keeping(&dir, keep));
        sleep(700);
        assert!(!file.exists());

        // Elsewhere than on Windows nothing is deleted.
        std::fs::write(&file, "c").expect("write");
        drop(InUse::keeping(&dir, None));
        sleep(100);
        assert!(file.exists());
    }

    #[test]
    fn clear_received_empties_the_folder() {
        let dir = std::env::temp_dir().join(format!("rdpv-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join("a.txt"), b"x").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join("sub").join("b.txt"), b"y").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(clear_received(&dir), 2);
        assert_eq!(std::fs::read_dir(&dir).map(|e| e.count()).unwrap_or(9), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_path_on_empty_dir_is_plain() {
        let dir = std::env::temp_dir().join(format!("cd-xfer-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = unique_path(&dir, "x.txt");
        assert_eq!(p, dir.join("x.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
