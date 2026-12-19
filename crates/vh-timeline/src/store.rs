use super::{
    MAX_UNDO_STEPS, ProjectTimeline, TimelineError, TimelineHistory, TimelineRevision,
    TimelineSuggestionBatch, VideoTrackClip,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};
use vh_core::ArtifactHash;
use vh_core::fs::write_atomic;

/// 32 MiB for current JSON, including legacy documents with embedded snapshots.
/// The independent history file has the same byte budget and at most 50 steps.
pub const MAX_TIMELINE_BYTES: u64 = 32 * 1024 * 1024;

const JOURNAL_FILE: &str = "timeline.journal";
const JOURNAL_MAGIC: &[u8; 4] = b"VHJ1";
const JOURNAL_HEADER_LEN: usize = 4 + 4 + 64;
const JOURNAL_CHUNK_BYTES: u64 = 512 * 1024;

fn invalid(reason: &str) -> TimelineError {
    TimelineError::InvalidOp(reason.into())
}

fn open(path: &Path, dir: bool, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(create).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(
            libc::O_NOFOLLOW | libc::O_NONBLOCK | if dir { libc::O_DIRECTORY } else { 0 },
        );
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    }
    if fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_symlink() || if dir { !m.is_dir() } else { !m.is_file() })
    {
        return Err(io::Error::other("expected regular path without symlinks"));
    }
    let file = options.open(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("Refusing timeline reparse point"));
        }
    }
    if !dir && !file.metadata()?.is_file() {
        return Err(io::Error::other("expected regular file"));
    }
    Ok(file)
}

// Pin each directory while traversing it so swapping work/ cannot redirect a write.
struct Directory {
    path: PathBuf,
    handle: File,
}
impl Directory {
    fn at(path: &Path) -> io::Result<Self> {
        let file = open(path, true, false)?;
        #[cfg(target_os = "linux")]
        let path = {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
        };
        #[cfg(not(target_os = "linux"))]
        let path = path.to_path_buf();
        Ok(Self { path, handle: file })
    }
    fn project(root: &Path) -> io::Result<Self> {
        // A vault path must also refuse links inside Projects/Active.
        if let Some(active) = root.parent().filter(|p| p.ends_with("Projects/Active"))
            && let Some(vault) = active.ancestors().nth(2)
            && let Some(name) = root.file_name()
        {
            let projects = Self::at(&Self::at(vault)?.path.join("Projects"))?;
            let active = Self::at(&projects.path.join("Active"))?;
            return Self::at(&active.path.join(name));
        }
        Self::at(root)
    }
    fn work(root: &Path) -> io::Result<Self> {
        Self::at(&Self::project(root)?.path.join("work"))
    }
    fn read(&self, name: &str, limit: u64) -> io::Result<String> {
        let file = open(&self.path.join(name), false, false)?;
        let mut raw = String::new();
        file.take(limit + 1).read_to_string(&mut raw)?;
        if raw.len() as u64 > limit {
            return Err(io::Error::other("file exceeds size limit"));
        }
        Ok(raw)
    }
    fn current(&self) -> io::Result<String> {
        self.read("timeline.json", MAX_TIMELINE_BYTES)
    }
}
fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

pub fn read_timeline_json(root: &Path) -> io::Result<Option<String>> {
    optional(Directory::work(root).and_then(|work| work.current()))
}

pub fn load_suggestion_batch(
    root: &Path,
    id: &str,
) -> Result<TimelineSuggestionBatch, TimelineError> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(invalid("invalid batch_id"));
    }
    let dir = Directory::at(&Directory::work(root)?.path.join("suggestions"))?;
    let raw = dir.read(&format!("{id}.json"), 1_048_576)?;
    let batch: TimelineSuggestionBatch = serde_json::from_str(&raw)?;
    if batch.id != id || batch.ops.len() > 256 {
        return Err(invalid("suggestion id mismatch or too many ops"));
    }
    Ok(batch)
}

#[derive(Serialize)]
struct Document<'a> {
    current: &'a TimelineRevision,
    generation: u64,
    history_slot: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    journal_checkpoint: Option<(&'a str, u64)>,
}
#[derive(Deserialize)]
struct DocumentMeta {
    #[serde(default)]
    timeline_id: Option<String>,
    #[serde(default)]
    journal_checkpoint: Option<(String, u64)>,
}
#[derive(Deserialize)]
struct Stacks {
    generation: u64,
    undo_stack: Vec<TimelineRevision>,
    redo_stack: Vec<TimelineRevision>,
}

#[derive(Serialize, Deserialize)]
struct JournalEntry {
    #[serde(default)]
    timeline_id: Option<String>,
    writer_id: String,
    seq: u64,
    base: Option<(u64, u64)>,
    generation: u64,
    undo_len: usize,
    redo_len: usize,
    current: TimelineRevision,
}

struct CachedJournal {
    root: PathBuf,
    writer_id: String,
    timeline_id: Option<String>,
    file: File,
    #[cfg(unix)]
    ino: u64,
    write_offset: u64,
    capacity: u64,
    last_seq: u64,
    first_frame_header: Option<[u8; JOURNAL_HEADER_LEN]>,
    last_frame_offset: u64,
    last_frame_header: Option<[u8; JOURNAL_HEADER_LEN]>,
}

thread_local! {
    static JOURNAL_CACHE: RefCell<Option<CachedJournal>> = const { RefCell::new(None) };
}

struct FileLockGuard<'a>(&'a File);
impl Drop for FileLockGuard<'_> {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock_journal_exclusive(file: &File) -> io::Result<FileLockGuard<'_>> {
    file.lock()?;
    Ok(FileLockGuard(file))
}

fn lock_journal_shared(file: &File) -> io::Result<FileLockGuard<'_>> {
    file.lock_shared()?;
    Ok(FileLockGuard(file))
}

fn read_doc_timeline_id(work: &Directory) -> Option<String> {
    let raw = work.current().ok()?;
    serde_json::from_str::<DocumentMeta>(&raw)
        .ok()
        .and_then(|meta| meta.timeline_id)
}

#[cfg(unix)]
fn file_inode_matches_path(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;

    let Ok(fmeta) = file.metadata() else {
        return false;
    };
    fs::symlink_metadata(path)
        .is_ok_and(|pmeta| !pmeta.is_symlink() && pmeta.is_file() && pmeta.ino() == fmeta.ino())
}

#[cfg(not(unix))]
fn file_inode_matches_path(_file: &File, path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|pmeta| !pmeta.is_symlink() && pmeta.is_file())
}

#[cfg(unix)]
fn read_exact_at_offset(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<bool> {
    use std::os::unix::fs::FileExt as _;

    while !buf.is_empty() {
        let n = file.read_at(buf, offset)?;
        if n == 0 {
            return Ok(false);
        }
        buf = &mut buf[n..];
        offset = offset.saturating_add(n as u64);
    }
    Ok(true)
}

#[cfg(not(unix))]
fn read_exact_at_offset(file: &File, buf: &mut [u8], offset: u64) -> io::Result<bool> {
    use std::io::Seek as _;

    let mut f = file.try_clone()?;
    f.seek(io::SeekFrom::Start(offset))?;
    match f.read_exact(buf) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(err) => Err(err),
    }
}

fn encode_journal_frame(
    entry: &JournalEntry,
) -> Result<(Vec<u8>, [u8; JOURNAL_HEADER_LEN]), TimelineError> {
    let payload = serde_json::to_vec(entry)?;
    let len = u32::try_from(payload.len())
        .map_err(|_| invalid("timeline journal entry exceeds size limit"))?;
    if u64::from(len) > MAX_TIMELINE_BYTES {
        return Err(invalid("timeline journal entry exceeds size limit"));
    }
    let hash_hex = ArtifactHash::of_slice(&payload).to_hex();
    let mut header = [0u8; JOURNAL_HEADER_LEN];
    header[0..4].copy_from_slice(JOURNAL_MAGIC);
    header[4..8].copy_from_slice(&len.to_le_bytes());
    header[8..JOURNAL_HEADER_LEN].copy_from_slice(hash_hex.as_bytes());
    let mut frame = Vec::with_capacity(JOURNAL_HEADER_LEN + payload.len() + 4);
    frame.extend_from_slice(&header);
    frame.extend_from_slice(&payload);
    // Zero-magic terminator written in the same pwrite so stale bytes from prior cycles never parse.
    frame.extend_from_slice(&[0u8; 4]);
    Ok((frame, header))
}

struct JournalScan {
    entries: Vec<JournalEntry>,
    tail_offset: u64,
    first_header: Option<[u8; JOURNAL_HEADER_LEN]>,
    last_frame_offset: u64,
    last_header: Option<[u8; JOURNAL_HEADER_LEN]>,
    damaged_at: Option<u64>,
}

fn scan_journal_frames(file: &File) -> io::Result<JournalScan> {
    let file_len = file.metadata()?.len();
    let mut entries = Vec::new();
    let mut pos = 0u64;
    let mut first_header: Option<[u8; JOURNAL_HEADER_LEN]> = None;
    let mut last_frame_offset = 0u64;
    let mut last_header: Option<[u8; JOURNAL_HEADER_LEN]> = None;
    let mut damaged_at: Option<u64> = None;

    loop {
        if pos.saturating_add(4) > file_len || pos >= MAX_TIMELINE_BYTES {
            break;
        }
        let mut magic = [0u8; 4];
        if !read_exact_at_offset(file, &mut magic, pos)? {
            break;
        }
        if magic == [0u8; 4] {
            // Clean logical end-of-journal terminator.
            break;
        }
        if magic != *JOURNAL_MAGIC
            || pos.saturating_add(JOURNAL_HEADER_LEN as u64) > file_len
            || pos.saturating_add(JOURNAL_HEADER_LEN as u64) > MAX_TIMELINE_BYTES
        {
            damaged_at = Some(pos);
            break;
        }
        let mut header = [0u8; JOURNAL_HEADER_LEN];
        if !read_exact_at_offset(file, &mut header, pos)? {
            damaged_at = Some(pos);
            break;
        }
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let frame_end = pos
            .saturating_add(JOURNAL_HEADER_LEN as u64)
            .saturating_add(len as u64);
        if len == 0 || frame_end > file_len || frame_end > MAX_TIMELINE_BYTES {
            damaged_at = Some(pos);
            break;
        }
        let mut payload = vec![0u8; len];
        if !read_exact_at_offset(
            file,
            &mut payload,
            pos.saturating_add(JOURNAL_HEADER_LEN as u64),
        )? {
            damaged_at = Some(pos);
            break;
        }
        let expected_hex = &header[8..JOURNAL_HEADER_LEN];
        let actual_hex = ArtifactHash::of_slice(&payload).to_hex();
        if actual_hex.as_bytes() != expected_hex {
            damaged_at = Some(pos);
            break;
        }
        let Ok(entry) = serde_json::from_slice::<JournalEntry>(&payload) else {
            damaged_at = Some(pos);
            break;
        };
        if first_header.is_none() {
            first_header = Some(header);
        }
        last_frame_offset = pos;
        last_header = Some(header);
        entries.push(entry);
        pos = frame_end;
    }

    Ok(JournalScan {
        entries,
        tail_offset: pos,
        first_header,
        last_frame_offset,
        last_header,
        damaged_at,
    })
}

/// Checks whether any valid, checksum-verified, eligible frame exists after a damaged frame.
/// Distinguishes a corrupt middle frame (must surface an error and never revive undone edits)
/// from a benign torn trailing frame left by a crash mid-write.
fn has_valid_eligible_frame_after(
    file: &File,
    damaged_offset: u64,
    is_eligible: &impl Fn(&JournalEntry) -> bool,
) -> bool {
    let Ok(meta) = file.metadata() else {
        return false;
    };
    let end = meta.len().min(MAX_TIMELINE_BYTES);
    let scan_start = damaged_offset.saturating_add(1);
    if scan_start >= end {
        return false;
    }
    let remaining_len = (end - scan_start) as usize;
    let mut buf = vec![0u8; remaining_len];
    if !read_exact_at_offset(file, &mut buf, scan_start).unwrap_or(false) {
        return false;
    }
    let mut idx = 0usize;
    while idx.saturating_add(JOURNAL_HEADER_LEN) <= buf.len() {
        if &buf[idx..idx + 4] == JOURNAL_MAGIC {
            let len = u32::from_le_bytes([buf[idx + 4], buf[idx + 5], buf[idx + 6], buf[idx + 7]])
                as usize;
            let payload_start = idx + JOURNAL_HEADER_LEN;
            let payload_end = payload_start.saturating_add(len);
            if len > 0 && payload_end <= buf.len() {
                let payload = &buf[payload_start..payload_end];
                let actual_hex = ArtifactHash::of_slice(payload).to_hex();
                if actual_hex.as_bytes() == &buf[idx + 8..payload_start]
                    && let Ok(entry) = serde_json::from_slice::<JournalEntry>(payload)
                    && is_eligible(&entry)
                {
                    return true;
                }
            }
        }
        idx += 1;
    }
    false
}

fn cached_tail_still_valid(cached: &CachedJournal) -> bool {
    if cached.write_offset == 0 {
        let mut z = [0u8; 4];
        return read_exact_at_offset(&cached.file, &mut z, 0).unwrap_or(false) && z == [0u8; 4];
    }
    let Some(first_hdr) = cached.first_frame_header else {
        return false;
    };
    let Some(last_hdr) = cached.last_frame_header else {
        return false;
    };
    let mut probe_first = [0u8; JOURNAL_HEADER_LEN];
    if !read_exact_at_offset(&cached.file, &mut probe_first, 0).unwrap_or(false)
        || probe_first != first_hdr
    {
        return false;
    }
    if cached.last_frame_offset > 0 {
        let mut probe_last = [0u8; JOURNAL_HEADER_LEN];
        if !read_exact_at_offset(&cached.file, &mut probe_last, cached.last_frame_offset)
            .unwrap_or(false)
            || probe_last != last_hdr
        {
            return false;
        }
    }
    let mut tail_zero = [0u8; 4];
    read_exact_at_offset(&cached.file, &mut tail_zero, cached.write_offset).unwrap_or(false)
        && tail_zero == [0u8; 4]
}

#[cfg(unix)]
fn write_all_at_offset(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt as _;

    while !buf.is_empty() {
        let written = file.write_at(buf, offset)?;
        if written == 0 {
            return Err(io::Error::from(io::ErrorKind::WriteZero));
        }
        buf = &buf[written..];
        offset = offset.saturating_add(written as u64);
    }
    Ok(())
}

#[cfg(not(unix))]
fn write_all_at_offset(mut file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    use std::io::{Seek as _, Write as _};

    file.seek(io::SeekFrom::Start(offset))?;
    file.write_all(buf)
}

fn extend_with_zeros(file: &File, from: u64, to: u64) -> io::Result<()> {
    if to <= from {
        return Ok(());
    }
    let zeros = [0u8; 8 * 1024];
    let mut pos = from;
    while pos < to {
        let chunk = ((to - pos) as usize).min(zeros.len());
        write_all_at_offset(file, &zeros[..chunk], pos)?;
        pos += chunk as u64;
    }
    Ok(())
}

fn sidecar(slot: bool) -> &'static str {
    if slot {
        "timeline.history.1.json"
    } else {
        "timeline.history.0.json"
    }
}

// Serialize nearest steps first, stopping at the byte budget even for very large clips.
fn stacks(h: &TimelineHistory, generation: u64) -> Result<Vec<u8>, TimelineError> {
    let mut undo = Vec::new();
    let mut redo = Vec::new();
    let mut remaining = MAX_TIMELINE_BYTES as usize - 128;
    let mut steps = 0;
    for index in 0..MAX_UNDO_STEPS {
        for (stack, out) in [(&h.undo_stack, &mut undo), (&h.redo_stack, &mut redo)] {
            if steps == MAX_UNDO_STEPS || out.len() != index || index >= stack.len() {
                continue;
            }
            let bytes = serde_json::to_vec(&stack[stack.len() - 1 - index])?;
            if bytes.len() < remaining {
                remaining -= bytes.len() + 1;
                steps += 1;
                out.push(bytes);
            }
        }
    }
    let mut raw = format!(r#"{{"generation":{generation},"undo_stack":["#).into_bytes();
    for (items, end) in [(undo, &b"],\"redo_stack\":["[..]), (redo, &b"]}"[..])] {
        for (i, item) in items.into_iter().rev().enumerate() {
            if i > 0 {
                raw.push(b',');
            }
            raw.extend(item);
        }
        raw.extend(end);
    }
    Ok(raw)
}

impl TimelineHistory {
    fn parse(raw: &str) -> Result<Self, TimelineError> {
        let mut h: Self = serde_json::from_str(raw)?;
        h.generation = h.generation.max(h.current.revision);
        for stack in [&mut h.undo_stack, &mut h.redo_stack] {
            stack.drain(..stack.len().saturating_sub(MAX_UNDO_STEPS));
            for entry in &*stack {
                h.generation = h.generation.max(entry.revision);
            }
        }
        h.base = Some((h.current.revision, h.generation));
        Ok(h)
    }
    fn read(work: &Directory) -> Result<Option<Self>, TimelineError> {
        let Some(raw) = optional(work.current())? else {
            return Ok(None);
        };
        let mut h = Self::parse(&raw)?;
        if let Some(slot) = h.history_slot {
            h.read_sidecar(work, slot)?;
        }
        let meta = serde_json::from_str::<DocumentMeta>(&raw).ok();
        let doc_timeline_id = meta.as_ref().and_then(|m| m.timeline_id.as_deref());
        let checkpoint = meta.as_ref().and_then(|m| m.journal_checkpoint.as_ref());
        h.replay_journal(work, doc_timeline_id, checkpoint)?;
        Ok(Some(h))
    }

    fn replay_journal(
        &mut self,
        work: &Directory,
        doc_timeline_id: Option<&str>,
        checkpoint: Option<&(String, u64)>,
    ) -> Result<(), TimelineError> {
        let Some(file) = optional(open(&work.path.join(JOURNAL_FILE), false, false))? else {
            return Ok(());
        };
        let _lock = lock_journal_shared(&file)?;
        let scan = scan_journal_frames(&file)?;
        let stored_base = self.base;
        let is_eligible = |entry: &JournalEntry| -> bool {
            if entry.timeline_id.as_deref() != doc_timeline_id {
                // A cached legacy writer can append before its first reset adopts the ID.
                return entry.timeline_id.is_none()
                    && doc_timeline_id.is_some()
                    && checkpoint.is_some_and(|(writer, seq)| {
                        writer == &entry.writer_id && entry.seq > *seq
                    });
            }
            if let Some((cw, cseq)) = checkpoint
                && &entry.writer_id == cw
            {
                return entry.seq > *cseq;
            }
            entry.base == stored_base
        };

        if let Some(damaged_offset) = scan.damaged_at
            && has_valid_eligible_frame_after(&file, damaged_offset, &is_eligible)
        {
            return Err(invalid(
                "timeline journal is corrupt: damaged frame before later edits",
            ));
        }

        if scan.entries.is_empty() {
            return Ok(());
        }

        let mut last_seq_by_writer: std::collections::HashMap<String, u64> =
            std::collections::HashMap::new();
        for entry in scan.entries {
            if !is_eligible(&entry) {
                continue;
            }
            let last_seq = last_seq_by_writer
                .get(&entry.writer_id)
                .copied()
                .unwrap_or(0);
            if entry.seq <= last_seq {
                continue;
            }
            last_seq_by_writer.insert(entry.writer_id.clone(), entry.seq);
            self.apply_journal_entry(entry);
        }
        // Keep `self.base` at `timeline.json`'s actual on-disk CAS pair so a subsequent
        // `save_atomic` passes CAS and persists the replayed state cleanly.
        self.base = stored_base;
        Ok(())
    }

    fn apply_journal_entry(&mut self, entry: JournalEntry) {
        let cur_undo = self.undo_stack.len();
        let cur_redo = self.redo_stack.len();
        if entry.undo_len + 1 == cur_undo
            && entry.redo_len == cur_redo + 1
            && self
                .undo_stack
                .last()
                .is_some_and(|r| r.revision == entry.current.revision)
        {
            let _ = self.undo_stack.pop();
            let prev = std::mem::replace(&mut self.current, entry.current);
            self.redo_stack.push(prev);
        } else if entry.undo_len == cur_undo + 1
            && entry.redo_len + 1 == cur_redo
            && self
                .redo_stack
                .last()
                .is_some_and(|r| r.revision == entry.current.revision)
        {
            let _ = self.redo_stack.pop();
            let prev = std::mem::replace(&mut self.current, entry.current);
            self.undo_stack.push(prev);
        } else if entry.current.revision == self.current.revision
            && entry.undo_len == cur_undo
            && entry.redo_len == cur_redo
        {
            self.current = entry.current;
        } else {
            let prev = std::mem::replace(&mut self.current, entry.current);
            self.undo_stack.push(prev);
            if self.undo_stack.len() > MAX_UNDO_STEPS {
                let overflow = self.undo_stack.len() - MAX_UNDO_STEPS;
                self.undo_stack.drain(0..overflow);
            }
            self.redo_stack.clear();
        }
        self.generation = self
            .generation
            .max(entry.generation)
            .max(self.current.revision);
    }
    fn read_sidecar(&mut self, work: &Directory, slot: bool) -> Result<(), TimelineError> {
        let Some(raw) = optional(work.read(sidecar(slot), MAX_TIMELINE_BYTES))? else {
            // A standalone copy of timeline.json still carries the entire current edit.
            return Ok(());
        };
        let stacks: Stacks = serde_json::from_str(&raw)?;
        if stacks.generation != self.generation
            || stacks.undo_stack.len() + stacks.redo_stack.len() > MAX_UNDO_STEPS
        {
            return Err(invalid("invalid timeline history"));
        }
        self.undo_stack = stacks.undo_stack;
        self.redo_stack = stacks.redo_stack;
        Ok(())
    }
    /// Read the current edit and matching history without creating files.
    pub fn load_if_exists(root: &Path) -> Result<Option<Self>, TimelineError> {
        let Some(work) = optional(Directory::work(root))? else {
            return Ok(None);
        };
        let lock = optional(open(&work.path.join("timeline.lock"), false, false))?;
        if let Some(lock) = &lock {
            lock.lock_shared()?;
        }
        Self::read(&work)
    }

    // Optimistic edits can take arbitrarily long (including a full render). Hold the
    // writer lock only for the authoritative reread, comparison and replacement.
    fn locked<T>(
        root: &Path,
        action: impl FnOnce(&Directory) -> Result<T, TimelineError>,
    ) -> Result<T, TimelineError> {
        fs::create_dir_all(root)?;
        let project = Directory::project(root)?;
        fs::create_dir_all(project.path.join("work"))?;
        let work = Directory::at(&project.path.join("work"))?;
        let lock = open(&work.path.join("timeline.lock"), false, true)?;
        lock.lock()?;
        action(&work)
    }

    pub fn load_or_init(
        root: &Path,
        title: &str,
        seed: &[(PathBuf, String, u64)],
    ) -> Result<Self, TimelineError> {
        if let Some(h) = Self::load_if_exists(root)? {
            return Ok(h);
        }
        Self::locked(root, |work| {
            if let Some(h) = Self::read(work)? {
                return Ok(h);
            }
            let mut history = Self::new(ProjectTimeline {
                title: title.to_owned(),
                video_clips: seed
                    .iter()
                    .map(|(p, l, d)| VideoTrackClip::new(p.clone(), l.clone(), *d))
                    .collect(),
                ..ProjectTimeline::default()
            });
            history.publish(work, None)?;
            Ok(history)
        })
    }

    pub fn recover_corrupt(
        root: &Path,
        timeline: ProjectTimeline,
    ) -> Result<(Self, String), TimelineError> {
        Self::locked(root, |work| {
            let raw = work.current()?;
            let mut h = Self::new(timeline);
            let suffix = ulid::Ulid::new();
            let backup = |name: &str| -> io::Result<String> {
                let target = format!("{name}.broken-{suffix}");
                fs::hard_link(work.path.join(name), work.path.join(&target))?;
                Ok(target)
            };
            if let Ok(mut current) = Self::parse(&raw) {
                let Some(slot) = current.history_slot else {
                    return Err(invalid("Timeline changed. Reopen the project."));
                };
                match current.read_sidecar(work, slot) {
                    Ok(()) => return Err(invalid("Timeline changed. Reopen the project.")),
                    Err(TimelineError::Json(_)) => (),
                    Err(error) => return Err(error),
                }
                backup(sidecar(slot))?;
                // Publish into the other slot and advance past the known generation
                // even though the damaged history cannot supply its header.
                h.history_slot = Some(slot);
                h.base = current.base;
            }
            let backup = backup("timeline.json")?;
            let _ = fs::remove_file(work.path.join(JOURNAL_FILE));
            h.publish(work, None)?;
            Ok((h, backup))
        })
    }

    /// Returns the number of entries currently on the redo stack.
    pub fn redo_count(&self) -> usize {
        self.redo_stack.len()
    }

    /// Append one crash-safe, `fdatasync`ed edit frame to `work/timeline.journal` using a
    /// preallocated file cached per worker thread so UI-blocking edit durability stays fast.
    #[allow(clippy::too_many_arguments)]
    pub fn append_journal_entry(
        root: &Path,
        writer_id: &str,
        seq: u64,
        base: Option<(u64, u64)>,
        generation: u64,
        undo_len: usize,
        redo_len: usize,
        current: &TimelineRevision,
    ) -> Result<(), TimelineError> {
        JOURNAL_CACHE.with(|cell| {
            let mut slot = cell.borrow_mut();

            // Reuse the open handle only if root, writer_id, and inode still match.
            let reusable = slot.as_ref().is_some_and(|cached| {
                if cached.root != root || cached.writer_id != writer_id {
                    return false;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt as _;
                    fs::symlink_metadata(root.join("work").join(JOURNAL_FILE))
                        .is_ok_and(|m| !m.is_symlink() && m.is_file() && m.ino() == cached.ino)
                }
                #[cfg(not(unix))]
                true
            });
            if !reusable {
                *slot = None;
            }

            let mut newly_created = false;
            let mut reused = false;
            if let Some(cached) = slot.as_mut() {
                cached.file.lock()?;
                if file_inode_matches_path(&cached.file, &root.join("work").join(JOURNAL_FILE)) {
                    reused = true;
                } else {
                    let _ = cached.file.unlock();
                    *slot = None;
                }
            }

            if slot.is_none() {
                let project = Directory::project(root)?;
                let work_path = project.path.join("work");
                fs::create_dir_all(&work_path)?;
                let work = Directory::at(&work_path)?;
                let jpath = work.path.join(JOURNAL_FILE);
                let timeline_id = read_doc_timeline_id(&work);

                let (file, existed) = {
                    let mut opened = None;
                    for _ in 0..4 {
                        let existed = fs::symlink_metadata(&jpath).is_ok();
                        let candidate = open(&jpath, false, true)?;
                        candidate.lock()?;
                        if file_inode_matches_path(&candidate, &jpath) {
                            opened = Some((candidate, existed));
                            break;
                        }
                        let _ = candidate.unlock();
                    }
                    opened.ok_or_else(|| {
                        TimelineError::Io(io::Error::other(
                            "timeline journal replaced concurrently",
                        ))
                    })?
                };

                let meta = file.metadata()?;
                let current_len = meta.len();
                let mut capacity = current_len;
                let mut need_dir_sync = !existed;
                let (write_offset, first_frame_header, last_frame_offset, last_frame_header) =
                    if capacity < JOURNAL_CHUNK_BYTES {
                        let target = JOURNAL_CHUNK_BYTES;
                        if let Err(err) = extend_with_zeros(&file, current_len, target) {
                            let _ = file.unlock();
                            if !existed {
                                let _ = fs::remove_file(&jpath);
                            }
                            return Err(TimelineError::Io(err));
                        }
                        capacity = target;
                        need_dir_sync = true;
                        (0, None, 0, None)
                    } else {
                        // Never overwrite another writer's or prior session's pending frames:
                        // scan to the live tail and append after existing valid frames.
                        let scan = match scan_journal_frames(&file) {
                            Ok(s) => s,
                            Err(err) => {
                                let _ = file.unlock();
                                return Err(TimelineError::Io(err));
                            }
                        };
                        (
                            scan.tail_offset,
                            scan.first_header,
                            scan.last_frame_offset,
                            scan.last_header,
                        )
                    };
                if need_dir_sync {
                    let synced = file.sync_all();
                    #[cfg(not(windows))]
                    let synced = synced.and_then(|()| work.handle.sync_all());
                    if let Err(err) = synced {
                        let _ = file.unlock();
                        if !existed {
                            let _ = fs::remove_file(&jpath);
                        }
                        return Err(TimelineError::Io(err));
                    }
                    newly_created = true;
                }
                #[cfg(unix)]
                let ino = {
                    use std::os::unix::fs::MetadataExt as _;
                    meta.ino()
                };
                *slot = Some(CachedJournal {
                    root: root.to_path_buf(),
                    writer_id: writer_id.to_owned(),
                    timeline_id,
                    file,
                    #[cfg(unix)]
                    ino,
                    write_offset,
                    capacity,
                    last_seq: 0,
                    first_frame_header,
                    last_frame_offset,
                    last_frame_header,
                });
            }

            let res: Result<(), TimelineError> = (|| {
                let cached = slot.as_mut().expect("journal handle initialized");
                // Keep all fallible cache refreshes inside the append cleanup boundary.
                if reused && !cached_tail_still_valid(cached) {
                    let scan = scan_journal_frames(&cached.file)?;
                    cached.write_offset = scan.tail_offset;
                    cached.first_frame_header = scan.first_header;
                    cached.last_frame_offset = scan.last_frame_offset;
                    cached.last_frame_header = scan.last_header;
                    cached.capacity = cached.file.metadata()?.len();
                }
                let entry = JournalEntry {
                    timeline_id: cached.timeline_id.clone(),
                    writer_id: writer_id.to_owned(),
                    seq,
                    base,
                    generation,
                    undo_len,
                    redo_len,
                    current: current.clone(),
                };
                let (frame, header) = encode_journal_frame(&entry)?;
                let frame_payload_len = (frame.len() - 4) as u64;

                let needed = cached.write_offset.saturating_add(frame.len() as u64);
                let mut grew = false;
                if needed > cached.capacity {
                    let target = needed.next_multiple_of(JOURNAL_CHUNK_BYTES);
                    if target > MAX_TIMELINE_BYTES {
                        return Err(invalid("timeline journal exceeds size limit"));
                    }
                    extend_with_zeros(&cached.file, cached.capacity, target)?;
                    cached.capacity = target;
                    grew = true;
                }

                let frame_offset = cached.write_offset;
                write_all_at_offset(&cached.file, &frame, frame_offset)?;
                if grew || newly_created {
                    cached.file.sync_all()?;
                } else {
                    cached.file.sync_data()?;
                }
                if frame_offset == 0 {
                    cached.first_frame_header = Some(header);
                }
                cached.last_frame_offset = frame_offset;
                cached.last_frame_header = Some(header);
                cached.write_offset = frame_offset.saturating_add(frame_payload_len);
                cached.last_seq = cached.last_seq.max(seq);
                Ok(())
            })();

            if let Some(cached) = slot.as_ref() {
                let _ = cached.file.unlock();
            }
            if res.is_err() {
                if newly_created && let Ok(work) = Directory::work(root) {
                    let _ = fs::remove_file(work.path.join(JOURNAL_FILE));
                }
                *slot = None;
            }
            res
        })
    }

    /// Logically truncate (or remove on shutdown/project-switch) `work/timeline.journal`
    /// once a full `save_atomic_checkpoint` has persisted all edits up to `up_to_seq`.
    /// Never removes or truncates frames belonging to another writer or newer than `up_to_seq`.
    pub fn reset_journal(root: &Path, writer_id: &str, up_to_seq: u64, remove_file: bool) {
        JOURNAL_CACHE.with(|cell| {
            let mut slot = cell.borrow_mut();
            let matches_cache = slot
                .as_ref()
                .is_some_and(|c| c.root == root && c.writer_id == writer_id);
            if matches_cache && slot.as_ref().is_some_and(|c| c.last_seq > up_to_seq) {
                // Newer edits from this writer were already journaled after the save finished.
                return;
            }
            let Ok(work) = Directory::work(root) else {
                if matches_cache && remove_file {
                    *slot = None;
                }
                return;
            };
            let jpath = work.path.join(JOURNAL_FILE);
            let Ok(Some(file)) = optional(open(&jpath, false, false)) else {
                if matches_cache && remove_file {
                    *slot = None;
                }
                return;
            };
            let Ok(guard) = lock_journal_exclusive(&file) else {
                if matches_cache && remove_file {
                    *slot = None;
                }
                return;
            };
            if !file_inode_matches_path(&file, &jpath) {
                drop(guard);
                if matches_cache && remove_file {
                    *slot = None;
                }
                return;
            }
            let Ok(scan) = scan_journal_frames(&file) else {
                drop(guard);
                if matches_cache && remove_file {
                    *slot = None;
                }
                return;
            };
            let has_other_or_newer = scan.damaged_at.is_some()
                || scan
                    .entries
                    .iter()
                    .any(|e| e.writer_id != writer_id || e.seq > up_to_seq);
            if has_other_or_newer {
                drop(guard);
                if matches_cache && remove_file {
                    *slot = None;
                }
                return;
            }

            if remove_file {
                let _ = fs::remove_file(&jpath);
                drop(guard);
                if matches_cache {
                    *slot = None;
                }
            } else if scan.tail_offset > 0 {
                // Open a writable fd (or reuse cached writable fd) to zero the leading magic.
                let cleared = if matches_cache
                    && let Some(cached) = slot.as_mut()
                    && file_inode_matches_path(&cached.file, &jpath)
                {
                    if write_all_at_offset(&cached.file, &[0u8; 4], 0).is_ok() {
                        let _ = cached.file.sync_data();
                        // A legacy document gains its ID at the first checkpoint.
                        if cached.timeline_id.is_none() {
                            cached.timeline_id = read_doc_timeline_id(&work);
                        }
                        cached.write_offset = 0;
                        cached.first_frame_header = None;
                        cached.last_frame_header = None;
                        cached.last_frame_offset = 0;
                        true
                    } else {
                        false
                    }
                } else if let Ok(wfile) = open(&jpath, false, true)
                    && file_inode_matches_path(&wfile, &jpath)
                {
                    write_all_at_offset(&wfile, &[0u8; 4], 0).is_ok() && wfile.sync_data().is_ok()
                } else {
                    false
                };
                drop(guard);
                if !cleared && matches_cache {
                    *slot = None;
                }
            } else {
                drop(guard);
                if matches_cache && let Some(cached) = slot.as_mut() {
                    cached.write_offset = 0;
                    cached.first_frame_header = None;
                    cached.last_frame_header = None;
                    cached.last_frame_offset = 0;
                }
            }
        });
    }

    /// Returns the `(revision, generation)` pair last observed on disk (via load or save),
    /// used for optimistic CAS conflict detection and recognizing Studio's own writes.
    pub fn saved_base(&self) -> Option<(u64, u64)> {
        self.base
    }

    /// Updates only the on-disk save bookkeeping (`base`, `history_slot`, and monotonic
    /// `generation`) from a completed background save of an earlier snapshot. Never alters
    /// `current`, `undo_stack`, or `redo_stack`, so the in-memory timeline remains authoritative.
    pub fn adopt_save_bookkeeping(&mut self, saved: &Self) {
        if saved.base.is_some() {
            self.base = saved.base;
            self.history_slot = saved.history_slot;
            self.generation = self.generation.max(saved.generation);
            if self.timeline_id.is_none() && saved.timeline_id.is_some() {
                self.timeline_id.clone_from(&saved.timeline_id);
            }
        }
    }

    /// Commit a prepared edit only if the loaded revision and generation are still
    /// current. New histories can only create a previously absent timeline.
    pub fn save_atomic(&mut self, root: &Path) -> Result<PathBuf, TimelineError> {
        self.save_atomic_inner(root, None)
    }

    /// Same optimistic CAS commit as [`Self::save_atomic`], recording the journal
    /// `(writer_id, journal_seq)` checkpoint inside `timeline.json` so crash recovery replays
    /// only journal entries strictly newer than this full save.
    pub fn save_atomic_checkpoint(
        &mut self,
        root: &Path,
        writer_id: &str,
        journal_seq: u64,
    ) -> Result<PathBuf, TimelineError> {
        self.save_atomic_inner(root, Some((writer_id, journal_seq)))
    }

    fn save_atomic_inner(
        &mut self,
        root: &Path,
        checkpoint: Option<(&str, u64)>,
    ) -> Result<PathBuf, TimelineError> {
        Self::locked(root, |work| {
            let stored = optional(work.current())?
                .map(|raw| Self::parse(&raw))
                .transpose()?;
            if stored.as_ref().and_then(|h| h.base) != self.base {
                return Err(TimelineError::Conflict {
                    revision: stored.as_ref().map_or(0, |h| h.current.revision),
                    generation: stored.as_ref().map_or(0, |h| h.generation),
                });
            }
            self.publish(work, checkpoint)?;
            Ok(Self::timeline_file(root))
        })
    }

    fn publish(
        &mut self,
        work: &Directory,
        checkpoint: Option<(&str, u64)>,
    ) -> Result<(), TimelineError> {
        let mut generation = self.generation.max(self.current.revision);
        // A repaired or recreated current file must not revive a stale writer.
        // The last matching sidecar still records the previous generation.
        let previous = if let Some((_, base)) = self.base {
            base
        } else {
            #[derive(Deserialize)]
            struct Header {
                generation: u64,
            }
            let mut highest = 0;
            for slot in [false, true] {
                if let Some(raw) = optional(work.read(sidecar(slot), MAX_TIMELINE_BYTES))?
                    && let Ok(header) = serde_json::from_str::<Header>(&raw)
                {
                    highest = highest.max(header.generation);
                }
            }
            highest
        };
        generation = generation.max(
            previous
                .checked_add(1)
                .ok_or_else(|| invalid("timeline generation exhausted"))?,
        );
        let slot = !self.history_slot.unwrap_or(true);
        let timeline_id = self
            .timeline_id
            .get_or_insert_with(|| ulid::Ulid::new().to_string())
            .clone();
        let raw = serde_json::to_vec(&Document {
            current: &self.current,
            generation,
            history_slot: slot,
            timeline_id: Some(timeline_id.as_str()),
            journal_checkpoint: checkpoint,
        })?;
        if raw.len() as u64 > MAX_TIMELINE_BYTES {
            return Err(invalid("timeline exceeds size limit"));
        }
        // Publish the new sidecar first. A crash before the current rename leaves
        // the previous pair intact. At most two slots exist even after a crash.
        write_atomic(&work.path.join(sidecar(slot)), &stacks(self, generation)?)?;
        write_atomic(&work.path.join("timeline.json"), &raw)?;
        if let Some(previous) = self.history_slot {
            let _ = fs::remove_file(work.path.join(sidecar(previous)));
        }
        self.history_slot = Some(slot);
        self.base = Some((self.current.revision, generation));
        self.generation = generation;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TimelineOp;

    #[test]
    fn suggestion_bounds_and_identity() -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let suggestions = root.join("work/suggestions");
        fs::create_dir_all(&suggestions)?;
        let path = suggestions.join("test.json");
        let mut batch = TimelineSuggestionBatch {
            id: "test".into(),
            author: "test".into(),
            summary: "test".into(),
            ops: vec![TimelineOp::SplitAt { timeline_ms: 10 }; 256],
            created_ms: 0,
        };
        fs::write(&path, serde_json::to_vec(&batch)?)?;
        assert!(load_suggestion_batch(root, "test").is_ok());
        assert!(load_suggestion_batch(root, "../suggestions/test").is_err());
        batch.ops.push(TimelineOp::SplitAt { timeline_ms: 11 });
        fs::write(&path, serde_json::to_vec(&batch)?)?;
        assert!(load_suggestion_batch(root, "test").is_err());
        batch.ops.clear();
        batch.summary = "a".repeat(1_048_576);
        fs::write(path, serde_json::to_vec(&batch)?)?;
        assert!(load_suggestion_batch(root, "test").is_err());
        Ok(())
    }

    #[test]
    fn failed_history_publish_preserves_current_and_undo() -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut h = TimelineHistory::load_or_init(root, "", &[])?;
        h.commit_timeline("test", "first", ProjectTimeline::default());
        let path = h.save_atomic(root)?;
        let original = fs::read(&path)?;
        let inactive = sidecar(!h.history_slot.expect("first slot"));
        fs::create_dir(root.join("work").join(inactive))?;
        h.undo();
        assert!(h.save_atomic(root).is_err());
        assert_eq!(fs::read(path)?, original);
        let old = TimelineHistory::load_or_init(root, "", &[])?;
        assert!(old.can_undo());
        assert!(!old.can_redo());
        Ok(())
    }

    #[test]
    fn recovery_does_not_revalidate_stale_writers() -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut stale = TimelineHistory::load_or_init(root, "", &[])?;
        fs::write(TimelineHistory::timeline_file(root), b"{broken")?;
        let (fresh, _) = TimelineHistory::recover_corrupt(root, ProjectTimeline::default())?;
        assert!(fresh.generation > stale.generation);
        assert!(matches!(
            stale.save_atomic(root),
            Err(TimelineError::Conflict { .. })
        ));
        Ok(())
    }

    #[test]
    fn oversized_current_is_refused_without_replacement() -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut h = TimelineHistory::load_or_init(root, "", &[])?;
        let path = TimelineHistory::timeline_file(root);
        File::options()
            .write(true)
            .open(&path)?
            .set_len(MAX_TIMELINE_BYTES + 1)?;
        assert!(read_timeline_json(root).is_err());
        assert!(TimelineHistory::load_if_exists(root).is_err());
        assert!(h.save_atomic(root).is_err());
        assert_eq!(path.metadata()?.len(), MAX_TIMELINE_BYTES + 1);
        Ok(())
    }

    #[test]
    fn adopt_save_bookkeeping_preserves_inplace_edits_and_keeps_cas_conflict()
    -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut live = TimelineHistory::load_or_init(root, "Start", &[])?;
        let mut tl1 = live.current.timeline.clone();
        tl1.video_clips.push(VideoTrackClip::new(
            "inputs/a.mp4".into(),
            "A".into(),
            1_000,
        ));
        live.commit_timeline("Human", "add", tl1);

        // Background worker saves a cloned snapshot of rev 2 (1000ms).
        let mut snap1 = live.clone();

        // While snap1 is saving, an in-place duration probe updates live to 5000ms.
        live.current.timeline.video_clips[0].source_out_ms = 5_000;

        snap1.save_atomic(root)?;
        live.adopt_save_bookkeeping(&snap1);

        // In-memory in-place edit is untouched, while CAS base and history_slot advanced.
        assert_eq!(live.current.timeline.video_clips[0].source_out_ms, 5_000);
        assert_eq!(live.saved_base(), snap1.saved_base());
        assert_eq!(live.history_slot, snap1.history_slot);

        // Follow-up save persists the in-place edit cleanly.
        let mut snap2 = live.clone();
        snap2.save_atomic(root)?;
        live.adopt_save_bookkeeping(&snap2);
        let on_disk = TimelineHistory::load_if_exists(root)?.expect("saved");
        assert_eq!(on_disk.current.timeline.video_clips[0].source_out_ms, 5_000);
        assert_eq!(live.saved_base(), on_disk.saved_base());

        // An external CLI write after snap2 still triggers a Conflict on the next Studio save.
        let mut cli = TimelineHistory::load_if_exists(root)?.expect("disk");
        let mut cli_tl = cli.current.timeline.clone();
        cli_tl.title = "CLI".to_owned();
        cli.commit_timeline("CLI", "cli", cli_tl);
        cli.save_atomic(root)?;

        let mut snap3 = live.clone();
        assert!(matches!(
            snap3.save_atomic(root),
            Err(TimelineError::Conflict { .. })
        ));
        Ok(())
    }

    #[test]
    fn journal_replays_commit_undo_redo_inplace_and_respects_cli_conflict()
    -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut h = TimelineHistory::load_or_init(root, "Init", &[])?;
        let writer = "writer-test-1";

        // Commit 1 (only journaled, not saved to timeline.json yet).
        let mut tl1 = h.current.timeline.clone();
        tl1.title = "Edit1".to_owned();
        tl1.video_clips.push(VideoTrackClip::new(
            "inputs/a.mp4".into(),
            "A".into(),
            1_000,
        ));
        h.commit_timeline("Human", "add A", tl1);
        TimelineHistory::append_journal_entry(
            root,
            writer,
            1,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )?;

        // In-place duration probe update (seq 2).
        h.current.timeline.video_clips[0].source_out_ms = 5_000;
        TimelineHistory::append_journal_entry(
            root,
            writer,
            2,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )?;

        // Commit 2 (seq 3), then Undo (seq 4), then Redo (seq 5).
        let mut tl2 = h.current.timeline.clone();
        tl2.title = "Edit2".to_owned();
        h.commit_timeline("Human", "rename", tl2);
        TimelineHistory::append_journal_entry(
            root,
            writer,
            3,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )?;
        assert!(h.undo().is_some());
        TimelineHistory::append_journal_entry(
            root,
            writer,
            4,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )?;
        assert!(h.redo().is_some());
        TimelineHistory::append_journal_entry(
            root,
            writer,
            5,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )?;

        // Reopen must replay all 5 entries with intact undo stack and probed duration.
        let mut reopened = TimelineHistory::load_if_exists(root)?.expect("reopened");
        assert_eq!(reopened.current.timeline.title, "Edit2");
        assert_eq!(
            reopened.current.timeline.video_clips[0].source_out_ms,
            5_000
        );
        assert_eq!(reopened.undo_count(), 2);
        assert_eq!(reopened.redo_count(), 0);
        // Reopened saved_base still matches on-disk timeline.json so next save_atomic succeeds.
        reopened.save_atomic_checkpoint(root, writer, 5)?;
        TimelineHistory::reset_journal(root, writer, 5, false);

        // Checkpoint continuation: save checkpoint at seq 6, journal seq 7 without saving it.
        let mut tl3 = reopened.current.timeline.clone();
        tl3.title = "Edit3".to_owned();
        reopened.commit_timeline("Human", "e3", tl3);
        TimelineHistory::append_journal_entry(
            root,
            writer,
            6,
            reopened.saved_base(),
            reopened.generation,
            reopened.undo_count(),
            reopened.redo_count(),
            &reopened.current,
        )?;
        let mut snap6 = reopened.clone();
        let mut tl4 = reopened.current.timeline.clone();
        tl4.title = "Edit4".to_owned();
        reopened.commit_timeline("Human", "e4", tl4);
        TimelineHistory::append_journal_entry(
            root,
            writer,
            7,
            reopened.saved_base(),
            reopened.generation,
            reopened.undo_count(),
            reopened.redo_count(),
            &reopened.current,
        )?;
        // Save 6 lands on disk while Edit 7 is only in the journal.
        snap6.save_atomic_checkpoint(root, writer, 6)?;
        // Reset for seq 6 must NOT erase seq 7.
        TimelineHistory::reset_journal(root, writer, 6, false);
        let after_crash = TimelineHistory::load_if_exists(root)?.expect("after crash");
        assert_eq!(after_crash.current.timeline.title, "Edit4");
        assert_eq!(after_crash.undo_count(), 4);

        // External CLI write supersedes stale journal entries.
        let mut cli = TimelineHistory::load_if_exists(root)?.expect("cli");
        let mut cli_tl = cli.current.timeline.clone();
        cli_tl.title = "ExternalCLI".to_owned();
        cli.commit_timeline("CLI", "cli", cli_tl);
        cli.save_atomic(root)?;

        // Studio with stale base appends a conflicting journal entry.
        let mut stale_tl = snap6.current.timeline.clone();
        stale_tl.title = "StaleStudio".to_owned();
        snap6.commit_timeline("Human", "stale", stale_tl);
        TimelineHistory::append_journal_entry(
            root,
            "stale-writer",
            1,
            snap6.saved_base(),
            snap6.generation,
            snap6.undo_count(),
            snap6.redo_count(),
            &snap6.current,
        )?;
        let disk = TimelineHistory::load_if_exists(root)?.expect("cli preserved");
        assert_eq!(disk.current.timeline.title, "ExternalCLI");

        // Clean up thread-local journal handle before tempdir drops.
        TimelineHistory::reset_journal(root, "stale-writer", 1, true);
        Ok(())
    }

    #[test]
    fn journal_ignores_torn_trailing_frame() -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut h = TimelineHistory::load_or_init(root, "Start", &[])?;
        let writer = "torn-writer";

        let mut tl1 = h.current.timeline.clone();
        tl1.title = "CompleteFrame".to_owned();
        h.commit_timeline("Human", "ok", tl1);
        TimelineHistory::append_journal_entry(
            root,
            writer,
            1,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )?;

        // Append a truncated/corrupted second frame right after the first valid frame.
        let jpath = root.join("work").join(JOURNAL_FILE);
        let mut bytes = fs::read(&jpath)?;
        let len1 = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        let offset2 = JOURNAL_HEADER_LEN + len1;
        bytes[offset2..offset2 + 4].copy_from_slice(JOURNAL_MAGIC);
        bytes[offset2 + 4..offset2 + 8].copy_from_slice(&128u32.to_le_bytes());
        bytes[offset2 + 8..offset2 + 16].copy_from_slice(b"corrupt!");
        fs::write(&jpath, bytes)?;

        let reopened = TimelineHistory::load_if_exists(root)?.expect("reopened");
        assert_eq!(reopened.current.timeline.title, "CompleteFrame");
        TimelineHistory::reset_journal(root, writer, 1, true);
        Ok(())
    }

    #[test]
    fn journal_append_300_clips_50_undos_timing() -> Result<(), TimelineError> {
        use std::time::Instant;

        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut h = TimelineHistory::load_or_init(root, "Bench300", &[])?;
        let mut base = h.current.timeline.clone();
        for i in 0..300 {
            base.video_clips.push(VideoTrackClip::new(
                format!("inputs/clip_{i:03}.mp4").into(),
                format!("Clip {i:03}"),
                2_000,
            ));
        }
        h.commit_timeline("Human", "seed-300", base);
        for step in 0..50 {
            let mut next = h.current.timeline.clone();
            next.title = format!("Warmup-{step}");
            h.commit_timeline("Human", "warmup", next);
        }
        h.save_atomic(root)?;

        // Measure synchronous save_atomic baseline (10 trials).
        let mut sync_save_us = Vec::with_capacity(10);
        for i in 0..10 {
            let mut next = h.current.timeline.clone();
            next.title = format!("Sync-{i}");
            h.commit_timeline("Human", "sync", next);
            let t0 = Instant::now();
            h.save_atomic(root)?;
            sync_save_us.push(t0.elapsed().as_micros());
        }
        sync_save_us.sort_unstable();

        // Warm up journal once (initial file creation), then measure 20 steady-state edits
        // including TimelineHistory::clone() + append_journal_entry().
        let writer = "bench-writer";
        let mut seq = 0u64;
        {
            let mut next = h.current.timeline.clone();
            next.title = "Warmup-J".to_owned();
            h.commit_timeline("Human", "warm", next);
            seq += 1;
            TimelineHistory::append_journal_entry(
                root,
                writer,
                seq,
                h.saved_base(),
                h.generation,
                h.undo_count(),
                h.redo_count(),
                &h.current,
            )?;
            h.save_atomic_checkpoint(root, writer, seq)?;
            TimelineHistory::reset_journal(root, writer, seq, false);
        }

        let mut clone_us = Vec::with_capacity(20);
        let mut journal_us = Vec::with_capacity(20);
        let mut total_us = Vec::with_capacity(20);
        for i in 0..20 {
            let mut next = h.current.timeline.clone();
            next.title = format!("J-{i}");
            h.commit_timeline("Human", "j", next);
            seq += 1;
            let t0 = Instant::now();
            let _snap = h.clone();
            let t_clone = t0.elapsed();
            TimelineHistory::append_journal_entry(
                root,
                writer,
                seq,
                h.saved_base(),
                h.generation,
                h.undo_count(),
                h.redo_count(),
                &h.current,
            )?;
            let t_total = t0.elapsed();
            clone_us.push(t_clone.as_micros());
            journal_us.push(t_total.saturating_sub(t_clone).as_micros());
            total_us.push(t_total.as_micros());
            h.save_atomic_checkpoint(root, writer, seq)?;
            TimelineHistory::reset_journal(root, writer, seq, false);
        }
        clone_us.sort_unstable();
        journal_us.sort_unstable();
        total_us.sort_unstable();
        eprintln!(
            "TIMELINE_300x50_SYNC_SAVE_ATOMIC_US: min={} median={} max={}",
            sync_save_us[0],
            sync_save_us[sync_save_us.len() / 2],
            sync_save_us[sync_save_us.len() - 1],
        );
        eprintln!(
            "TIMELINE_300x50_CLONE_US: min={} median={} max={}",
            clone_us[0],
            clone_us[clone_us.len() / 2],
            clone_us[clone_us.len() - 1],
        );
        eprintln!(
            "TIMELINE_300x50_JOURNAL_US: min={} median={} max={}",
            journal_us[0],
            journal_us[journal_us.len() / 2],
            journal_us[journal_us.len() - 1],
        );
        eprintln!(
            "TIMELINE_300x50_TOTAL_UI_US: min={} median={} max={}",
            total_us[0],
            total_us[total_us.len() / 2],
            total_us[total_us.len() - 1],
        );
        TimelineHistory::reset_journal(root, writer, seq, true);
        Ok(())
    }
}

#[test]
fn regression_legacy_checkpoint_replay() -> Result<(), TimelineError> {
    legacy_checkpoint(true)
}
#[test]
fn council_delayed_reset() -> Result<(), TimelineError> {
    legacy_checkpoint(false)
}
#[cfg(test)]
fn legacy_checkpoint(reset: bool) -> Result<(), TimelineError> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    TimelineHistory::load_or_init(root, "Init", &[])?;
    let path = root.join("work/timeline.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    doc.as_object_mut().unwrap().remove("timeline_id").unwrap();
    std::fs::write(&path, serde_json::to_vec(&doc)?)?;
    let mut h = TimelineHistory::load_if_exists(root)?.unwrap();
    for seq in 1..=2 {
        let mut edit = h.current.timeline.clone();
        edit.title = format!("Edit {seq}");
        h.commit_timeline("Human", "rename", edit);
        TimelineHistory::append_journal_entry(
            root,
            "writer",
            seq,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )?;
        if seq == 1 {
            h.save_atomic_checkpoint(root, "writer", seq)?;
            if reset {
                TimelineHistory::reset_journal(root, "writer", seq, false);
            }
        }
    }
    let recovered = TimelineHistory::load_if_exists(root)?.unwrap();
    assert_eq!(recovered.current.timeline.title, "Edit 2");
    if reset {
        // After reset the second frame has an explicit ID. A different ID must win.
        let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        doc["timeline_id"] = serde_json::json!("different");
        fs::write(&path, serde_json::to_vec(&doc)?)?;
        let recovered = TimelineHistory::load_if_exists(root)?.unwrap();
        assert_eq!(recovered.current.timeline.title, "Edit 1");
    } else {
        let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        for checkpoint in [("foreign", 1), ("writer", 2), ("writer", 3)] {
            doc["journal_checkpoint"] = serde_json::json!(checkpoint);
            fs::write(&path, serde_json::to_vec(&doc)?)?;
            let recovered = TimelineHistory::load_if_exists(root)?.unwrap();
            assert_eq!(recovered.current.timeline.title, "Edit 1");
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn council_scan_error_unlocks() -> Result<(), TimelineError> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let h = TimelineHistory::load_or_init(root, "Init", &[])?;
    let append = |seq| {
        TimelineHistory::append_journal_entry(
            root,
            "writer",
            seq,
            h.saved_base(),
            h.generation,
            h.undo_count(),
            h.redo_count(),
            &h.current,
        )
    };
    append(1)?;
    let path = root.join("work").join(JOURNAL_FILE);
    // Same inode and writable for locking, but positional reads will fail.
    let write_only = File::options().write(true).open(&path)?;
    let _duplicate = write_only.try_clone()?;
    JOURNAL_CACHE.with(|cache| cache.borrow_mut().as_mut().unwrap().file = write_only);
    assert!(append(2).is_err());
    JOURNAL_CACHE.with(|cache| assert!(cache.borrow().is_none()));
    File::open(path)?.try_lock().unwrap();
    Ok(())
}
