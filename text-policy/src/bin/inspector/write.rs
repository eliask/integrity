//! Writing accepted text to a file: `-o PATH`, which never writes over a file unless asked to and
//! never over the input, and `--in-place`, which replaces one regular file atomically. Both write
//! only a complete accepted result, after the check has finished.
//!
//! For streaming checks, [`StagedWriter`] and [`StagedSerializer`] spool accepted bytes to a
//! temporary file (lazily past 64 KiB) and publish nothing unless the check passes.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use text_policy::{OperationError, Resource};

use super::sha256::Sha256;
use super::{InputEncoding, Problem, quote};

/// In-memory staging buffer before spilling to a temporary file.
const STAGE_SPILL_BYTES: usize = 64 * 1024;
/// Buffer size for copying/verifying staged files.
const STAGE_IO_BUF_BYTES: usize = 64 * 1024;

/// Monotonic sequence number so parallel `--jobs` workers never collide on temp file names.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Whether this build can replace a file safely: keep its permissions and see its other names,
/// so as never to leave a hard link with the old text or write over the input under another
/// name. Stable Rust shows a file's links and identity only on Unix, so elsewhere, as on Windows
/// and WASI, replacing is refused rather than done without those checks.
#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
const fn can_replace() -> Result<(), &'static str> {
    Ok(())
}

#[cfg(not(unix))]
const fn can_replace() -> Result<(), &'static str> {
    Err(
        "this build cannot see a file's other names, so it does not replace files; write to a \
         new file and move it yourself",
    )
}

/// What identifies a file whatever name reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl Identity {
    pub(super) fn of(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }

    /// Whether two identities name the same file, whatever its contents.
    fn same_file(self, other: Self) -> bool {
        #[cfg(unix)]
        {
            self.device == other.device && self.inode == other.inode
        }
        #[cfg(not(unix))]
        {
            let _ = other;
            false
        }
    }
}

/// Captured metadata for a validated `--in-place` input file.
pub(super) struct InPlaceGuard {
    pub(super) identity: Identity,
    pub(super) permissions: fs::Permissions,
    pub(super) read_only: bool,
}

/// Open and validate a file for `--in-place` replacement: must be a regular file, not a symbolic
/// link, with a single hard link on Unix.
pub(super) fn open_in_place(path: &OsStr) -> Result<(File, InPlaceGuard), Problem> {
    can_replace().map_err(|why| {
        Problem::plain(format!("--in-place cannot replace {}: {why}", quote(path)))
    })?;
    let link = fs::symlink_metadata(path)
        .map_err(|error| Problem::io(format_args!("cannot read {}", quote(path)), &error))?;
    if link.file_type().is_symlink() {
        return Err(Problem::plain(format!(
            "--in-place does not follow the symbolic link {}; give the path of the file it names",
            quote(path)
        )));
    }
    if !link.is_file() {
        return Err(Problem::plain(format!(
            "--in-place needs a regular file, and {} is not one",
            quote(path)
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if link.nlink() > 1 {
            return Err(Problem::plain(format!(
                "--in-place refuses {}, which has {} hard links: replacing it would leave the other \
                 names with the old text; write the result with -o instead",
                quote(path),
                link.nlink()
            )));
        }
    }
    let file = File::open(path)
        .map_err(|error| Problem::io(format_args!("cannot read {}", quote(path)), &error))?;
    let metadata = file
        .metadata()
        .map_err(|error| Problem::io(format_args!("cannot read {}", quote(path)), &error))?;
    if !metadata.is_file() {
        return Err(Problem::plain(format!(
            "--in-place needs a regular file, and {} is not one",
            quote(path)
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() > 1 {
            return Err(Problem::plain(format!(
                "--in-place refuses {}, which has {} hard links: replacing it would leave the other \
                 names with the old text; write the result with -o instead",
                quote(path),
                metadata.nlink()
            )));
        }
    }
    let permissions = metadata.permissions();
    let read_only = permissions.readonly();
    Ok((
        file,
        InPlaceGuard {
            identity: Identity::of(&metadata),
            permissions,
            read_only,
        },
    ))
}

/// Refuse `option PATH`, such as `-o PATH`, before anything is read: an existing file without
/// `--overwrite`, or the input itself under any name, which `same` names, such as `is the input
/// file`.
pub(super) fn check_destination(
    option: &str,
    path: &OsStr,
    overwrite: bool,
    input: &OsStr,
    same: &str,
) -> Result<(), String> {
    // Replacing a name never writes through a link, so a link or another name of the file is
    // refused, as --in-place refuses it, rather than left with the old text.
    if fs::symlink_metadata(path).is_ok_and(|link| link.file_type().is_symlink()) {
        return Err(format!(
            "{option} {} is a symbolic link, which writing would replace rather than follow; give \
             the path of the file it names",
            quote(path)
        ));
    }
    let Ok(existing) = fs::metadata(path) else {
        return Ok(());
    };
    let is_input = input != "-"
        && fs::metadata(input).is_ok_and(|metadata| {
            Identity::of(&metadata).same_file(Identity::of(&existing))
                || fs::canonicalize(input).ok() == fs::canonicalize(path).ok()
        });
    if is_input {
        return Err(format!("{option} {} {same}", quote(path)));
    }
    if existing.is_dir() {
        return Err(format!("{option} {} is a directory", quote(path)));
    }
    if !existing.is_file() {
        return Err(format!("{option} {} is not a regular file", quote(path)));
    }
    if !overwrite {
        return Err(format!(
            "{option} {} exists; give --overwrite to replace it",
            quote(path)
        ));
    }
    can_replace().map_err(|why| format!("{option} {} exists, and {why}", quote(path)))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if existing.nlink() > 1 {
            return Err(format!(
                "{option} {} has {} hard links: replacing it would leave the other names with the \
                 old text",
                quote(path),
                existing.nlink()
            ));
        }
    }
    Ok(())
}

/// Write `bytes` to `path` for `-o`: a new file, or with `overwrite` a replacement written beside
/// it with the same permissions and renamed over it.
pub(super) fn to_file(path: &OsStr, bytes: &[u8], overwrite: bool) -> Result<(), Problem> {
    let path = Path::new(path);
    let fail = |error: io::Error| {
        Problem::io(
            format_args!("cannot write {}", quote(path.as_os_str())),
            &error,
        )
    };
    if overwrite {
        let permissions = fs::metadata(path)
            .ok()
            .map(|metadata| metadata.permissions());
        let (temp, _) = Temporary::beside(path).map_err(fail)?;
        temp.write(bytes, permissions).map_err(fail)?;
        return temp.rename_over(path).map_err(fail);
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => Problem::plain(format!(
                "-o {} exists; give --overwrite to replace it",
                quote(path.as_os_str())
            )),
            _ => fail(error),
        })?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    if let Err(error) = written {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(fail(error));
    }
    Ok(())
}

/// The file `--in-place` may replace, read: a regular file that is not a symbolic link and has
/// one name. Returns its bytes, at most `limit + 1` of them, and its identity.
pub(super) fn read_in_place(path: &OsStr, limit: usize) -> Result<(Vec<u8>, Identity), Problem> {
    let (file, guard) = open_in_place(path)?;
    let mut bytes = Vec::new();
    let cap = u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX);
    file.take(cap)
        .read_to_end(&mut bytes)
        .map_err(|error| Problem::io(format_args!("cannot read {}", quote(path)), &error))?;
    Ok((bytes, guard.identity))
}

fn read_bounded(path: &OsStr, limit: usize) -> io::Result<(Vec<u8>, Metadata)> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    let mut bytes = Vec::new();
    let cap = u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX);
    file.take(cap).read_to_end(&mut bytes)?;
    Ok((bytes, metadata))
}

/// Replace the file at `path`, read as `original` with identity `identity`, by `bytes`: written
/// to a new file in the same directory with the same permissions, flushed, and renamed over it
/// once the file is confirmed unchanged since it was read.
pub(super) fn in_place(
    path: &OsStr,
    original: &[u8],
    identity: Identity,
    bytes: &[u8],
) -> Result<(), Problem> {
    let target = Path::new(path);
    let fail =
        |error: io::Error| Problem::io(format_args!("cannot replace {}", quote(path)), &error);
    let permissions = fs::metadata(target).map_err(fail)?.permissions();
    let (temp, _) = Temporary::beside(target).map_err(fail)?;
    temp.write(bytes, Some(permissions)).map_err(fail)?;
    let unchanged = read_bounded(path, original.len())
        .is_ok_and(|(now, metadata)| now == original && Identity::of(&metadata) == identity);
    if !unchanged {
        return Err(Problem::plain(format!(
            "{} changed while it was checked; nothing was written",
            quote(path)
        )));
    }
    temp.rename_over(target).map_err(fail)
}

/// Verify in constant memory that `target` still has `expected_id`, `expected_len`, and
/// `expected_sha256`.
fn verify_file_hash(
    target: &Path,
    expected_id: Identity,
    expected_len: u64,
    expected_sha256: &[u8; 32],
    read_buf: &mut [u8],
) -> bool {
    let Ok(mut file) = File::open(target) else {
        return false;
    };
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    if Identity::of(&metadata) != expected_id {
        return false;
    }
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    loop {
        let Ok(n) = file.read(read_buf) else {
            return false;
        };
        if n == 0 {
            break;
        }
        total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        if total > expected_len {
            return false;
        }
        if let Some(chunk) = read_buf.get(..n) {
            hasher.update(chunk);
        }
    }
    total == expected_len && hasher.finalize() == *expected_sha256
}

/// Error returned while staging bytes for writing.
pub(super) enum StageError {
    Capacity(OperationError),
    Io(io::Error),
}

impl From<io::Error> for StageError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

enum StageMode {
    File {
        target: PathBuf,
        overwrite: bool,
    },
    InPlace {
        target: PathBuf,
        guard: InPlaceGuard,
    },
    Stdout,
}

/// Constant-memory staged output writer. Buffers up to [`STAGE_SPILL_BYTES`] in memory before
/// lazily spilling to a temporary file, and removes any unpublished temporary file on drop.
pub(super) struct StagedWriter {
    mode: StageMode,
    mem_buf: Vec<u8>,
    spilled: Option<(Temporary, BufWriter<File>)>,
    out_len: u64,
    hasher: Option<Sha256>,
}

impl StagedWriter {
    pub(super) fn new_file(path: &OsStr, overwrite: bool) -> Self {
        Self {
            mode: StageMode::File {
                target: PathBuf::from(path),
                overwrite,
            },
            mem_buf: Vec::new(),
            spilled: None,
            out_len: 0,
            hasher: None,
        }
    }

    pub(super) fn new_in_place(path: &OsStr, guard: InPlaceGuard) -> Self {
        Self {
            mode: StageMode::InPlace {
                target: PathBuf::from(path),
                guard,
            },
            mem_buf: Vec::new(),
            spilled: None,
            out_len: 0,
            hasher: Some(Sha256::new()),
        }
    }

    pub(super) fn new_stdout() -> Self {
        Self {
            mode: StageMode::Stdout,
            mem_buf: Vec::new(),
            spilled: None,
            out_len: 0,
            hasher: None,
        }
    }

    fn spill(&mut self) -> io::Result<()> {
        if self.spilled.is_some() {
            return Ok(());
        }
        let (temp, file) = match &self.mode {
            StageMode::File { target, .. } | StageMode::InPlace { target, .. } => {
                Temporary::beside(target)?
            }
            StageMode::Stdout => Temporary::in_temp_dir()?,
        };
        let mut writer = BufWriter::with_capacity(STAGE_IO_BUF_BYTES, file);
        if !self.mem_buf.is_empty() {
            writer.write_all(&self.mem_buf)?;
            self.mem_buf = Vec::new();
        }
        self.spilled = Some((temp, writer));
        Ok(())
    }

    pub(super) fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.out_len = self
            .out_len
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if let Some(hasher) = self.hasher.as_mut() {
            hasher.update(bytes);
        }
        if let Some((_, writer)) = self.spilled.as_mut() {
            return writer.write_all(bytes);
        }
        if self.mem_buf.len().saturating_add(bytes.len()) <= STAGE_SPILL_BYTES {
            self.mem_buf.extend_from_slice(bytes);
            return Ok(());
        }
        self.spill()?;
        if let Some((_, writer)) = self.spilled.as_mut() {
            writer.write_all(bytes)?;
        }
        Ok(())
    }

    /// Publish staged output for `-o PATH` (atomic hard link for non-overwrite on Unix, atomic
    /// rename for `--overwrite`).
    pub(super) fn finish_file(mut self) -> Result<u64, Problem> {
        let StageMode::File { target, overwrite } = &self.mode else {
            return Err(Problem::plain("internal error: wrong staged writer mode"));
        };
        let target = target.clone();
        let overwrite = *overwrite;
        let out_len = self.out_len;
        let fail = |error: io::Error| {
            Problem::io(
                format_args!("cannot write {}", quote(target.as_os_str())),
                &error,
            )
        };
        if !overwrite && self.spilled.is_none() {
            // Avoid leaving a temporary file if the destination already exists.
            return to_file(target.as_os_str(), &self.mem_buf, false).map(|()| out_len);
        }
        self.spill().map_err(fail)?;
        let Some((temp, mut writer)) = self.spilled.take() else {
            return Err(Problem::plain("internal error: missing staged file"));
        };
        writer.flush().map_err(fail)?;
        let file = writer.into_inner().map_err(|e| fail(e.into_error()))?;
        if overwrite && let Some(permissions) = fs::metadata(&target).ok().map(|m| m.permissions())
        {
            file.set_permissions(permissions).map_err(fail)?;
        }
        file.sync_all().map_err(fail)?;
        drop(file);
        if overwrite {
            temp.rename_over(&target).map_err(fail)?;
            return Ok(out_len);
        }
        #[cfg(unix)]
        {
            match fs::hard_link(&temp.path, &target) {
                Ok(()) => {
                    // Dropping `temp` unlinks the temporary name while leaving `target`.
                    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
                        let _ = File::open(parent).and_then(|directory| directory.sync_all());
                    }
                    Ok(out_len)
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    Err(Problem::plain(format!(
                        "-o {} exists; give --overwrite to replace it",
                        quote(target.as_os_str())
                    )))
                }
                Err(error) => Err(fail(error)),
            }
        }
        #[cfg(not(unix))]
        {
            if target.exists() {
                return Err(Problem::plain(format!(
                    "-o {} exists; give --overwrite to replace it",
                    quote(target.as_os_str())
                )));
            }
            temp.rename_over(&target).map_err(fail)?;
            Ok(out_len)
        }
    }

    /// Publish staged output for `--in-place` if bytes differ and the file did not change while
    /// being checked. Returns `Ok(true)` if replaced, `Ok(false)` if unchanged (preserving the
    /// target's inode and mtime).
    pub(super) fn finish_in_place(
        mut self,
        in_len: u64,
        in_sha256: &[u8; 32],
        verify_buf: &mut [u8],
    ) -> Result<bool, Problem> {
        let StageMode::InPlace { target, guard } = &self.mode else {
            return Err(Problem::plain("internal error: wrong staged writer mode"));
        };
        let target = target.clone();
        let identity = guard.identity;
        let permissions = guard.permissions.clone();
        let out_sha = self.hasher.take().map(Sha256::finalize);
        if self.out_len == in_len && out_sha.as_ref() == Some(in_sha256) {
            return Ok(false);
        }
        let fail = |error: io::Error| {
            Problem::io(
                format_args!("cannot replace {}", quote(target.as_os_str())),
                &error,
            )
        };
        self.spill().map_err(fail)?;
        let Some((temp, mut writer)) = self.spilled.take() else {
            return Err(Problem::plain("internal error: missing staged file"));
        };
        writer.flush().map_err(fail)?;
        let file = writer.into_inner().map_err(|e| fail(e.into_error()))?;
        file.set_permissions(permissions).map_err(fail)?;
        file.sync_all().map_err(fail)?;
        drop(file);
        if !verify_file_hash(&target, identity, in_len, in_sha256, verify_buf) {
            return Err(Problem::plain(format!(
                "{} changed while it was checked; nothing was written",
                quote(target.as_os_str())
            )));
        }
        temp.rename_over(&target).map_err(fail)?;
        Ok(true)
    }

    /// Stream staged `--write` output to `stdout` in constant memory.
    /// Returns `Ok(true)` if the reader left before all bytes were delivered.
    pub(super) fn finish_stdout(
        mut self,
        stdout: &mut super::Stdout,
        copy_buf: &mut [u8],
    ) -> Result<bool, Problem> {
        let fail = |error: io::Error| Problem::io("cannot write output", &error);
        if self.spilled.is_none() {
            stdout.write_all(&self.mem_buf).map_err(fail)?;
            if stdout.reader_left() {
                return Ok(true);
            }
            stdout.flush().map_err(fail)?;
            return Ok(stdout.reader_left());
        }
        let Some((_temp, mut writer)) = self.spilled.take() else {
            return Err(Problem::plain("internal error: missing staged file"));
        };
        writer.flush().map_err(fail)?;
        let mut file = writer.into_inner().map_err(|e| fail(e.into_error()))?;
        file.seek(SeekFrom::Start(0)).map_err(fail)?;
        loop {
            let n = file.read(copy_buf).map_err(fail)?;
            if n == 0 {
                break;
            }
            if let Some(chunk) = copy_buf.get(..n) {
                stdout.write_all(chunk).map_err(fail)?;
                if stdout.reader_left() {
                    return Ok(true);
                }
            }
        }
        stdout.flush().map_err(fail)?;
        Ok(stdout.reader_left())
    }
}

/// Serializes accepted UTF-8 chunks into a [`StagedWriter`] in constant memory: restores a
/// consumed leading BOM signature, applies `--line-endings crlf` across chunk boundaries, converts
/// to the input encoding, and enforces `--output-bytes`.
pub(super) struct StagedSerializer {
    writer: StagedWriter,
    encoding: InputEncoding,
    crlf: bool,
    output_limit: u64,
    prev_was_cr: bool,
    emitted_bytes: u64,
    utf8_crlf_len: u64,
    bom_pending: bool,
}

impl StagedSerializer {
    pub(super) const fn new(
        writer: StagedWriter,
        encoding: InputEncoding,
        crlf: bool,
        output_limit: u64,
        has_leading_bom: bool,
    ) -> Self {
        Self {
            writer,
            encoding,
            crlf,
            output_limit,
            prev_was_cr: false,
            emitted_bytes: 0,
            utf8_crlf_len: 0,
            bom_pending: has_leading_bom,
        }
    }

    pub(super) const fn emitted_bytes(&self) -> u64 {
        self.emitted_bytes
    }

    pub(super) const fn utf8_crlf_len(&self) -> u64 {
        self.utf8_crlf_len
    }

    fn emit_raw(&mut self, bytes: &[u8]) -> Result<(), StageError> {
        let added = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let next = self.emitted_bytes.saturating_add(added);
        if next > self.output_limit {
            return Err(StageError::Capacity(OperationError::Capacity {
                resource: Resource::Output,
                limit: self.output_limit,
            }));
        }
        self.writer.write_bytes(bytes)?;
        self.emitted_bytes = next;
        Ok(())
    }

    pub(super) fn flush_bom(&mut self) -> Result<(), StageError> {
        if !self.bom_pending {
            return Ok(());
        }
        self.bom_pending = false;
        let bom: &[u8] = match self.encoding {
            InputEncoding::Utf8 => b"\xEF\xBB\xBF",
            InputEncoding::Utf16Le => b"\xFF\xFE",
            InputEncoding::Utf16Be => b"\xFE\xFF",
        };
        self.emit_raw(bom)
    }

    pub(super) fn write_utf8(&mut self, text: &str) -> Result<(), StageError> {
        self.flush_bom()?;
        if text.is_empty() {
            return Ok(());
        }
        if !self.crlf && self.encoding == InputEncoding::Utf8 {
            self.utf8_crlf_len = self
                .utf8_crlf_len
                .saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
            return self.emit_raw(text.as_bytes());
        }
        let mut scratch = [0u8; 4096];
        let mut filled = 0usize;
        for ch in text.chars() {
            let need_cr = self.crlf && ch == '\n' && !self.prev_was_cr;
            if need_cr {
                self.utf8_crlf_len = self.utf8_crlf_len.saturating_add(1);
                if filled + 2 > scratch.len() {
                    if let Some(chunk) = scratch.get(..filled) {
                        self.emit_raw(chunk)?;
                    }
                    filled = 0;
                }
                match self.encoding {
                    InputEncoding::Utf8 => {
                        if let Some(slot) = scratch.get_mut(filled) {
                            *slot = b'\r';
                            filled += 1;
                        }
                    }
                    InputEncoding::Utf16Le => {
                        if let Some(dst) = scratch.get_mut(filled..filled + 2) {
                            dst.copy_from_slice(&u16::to_le_bytes(u16::from(b'\r')));
                            filled += 2;
                        }
                    }
                    InputEncoding::Utf16Be => {
                        if let Some(dst) = scratch.get_mut(filled..filled + 2) {
                            dst.copy_from_slice(&u16::to_be_bytes(u16::from(b'\r')));
                            filled += 2;
                        }
                    }
                }
            }
            self.utf8_crlf_len = self.utf8_crlf_len.saturating_add(ch.len_utf8() as u64);
            match self.encoding {
                InputEncoding::Utf8 => {
                    let mut tmp = [0u8; 4];
                    let encoded = ch.encode_utf8(&mut tmp).as_bytes();
                    if filled + encoded.len() > scratch.len() {
                        if let Some(chunk) = scratch.get(..filled) {
                            self.emit_raw(chunk)?;
                        }
                        filled = 0;
                    }
                    if let Some(dst) = scratch.get_mut(filled..filled + encoded.len()) {
                        dst.copy_from_slice(encoded);
                        filled += encoded.len();
                    }
                }
                InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
                    let mut units = [0u16; 2];
                    let encoded = ch.encode_utf16(&mut units);
                    let byte_len = encoded.len() * 2;
                    if filled + byte_len > scratch.len() {
                        if let Some(chunk) = scratch.get(..filled) {
                            self.emit_raw(chunk)?;
                        }
                        filled = 0;
                    }
                    for &mut unit in encoded {
                        let bytes = match self.encoding {
                            InputEncoding::Utf16Le => unit.to_le_bytes(),
                            _ => unit.to_be_bytes(),
                        };
                        if let Some(dst) = scratch.get_mut(filled..filled + 2) {
                            dst.copy_from_slice(&bytes);
                            filled += 2;
                        }
                    }
                }
            }
            self.prev_was_cr = ch == '\r';
        }
        if filled > 0
            && let Some(chunk) = scratch.get(..filled)
        {
            self.emit_raw(chunk)?;
        }
        Ok(())
    }

    pub(super) fn into_writer(mut self) -> Result<StagedWriter, StageError> {
        self.flush_bom()?;
        Ok(self.writer)
    }
}

/// A new file beside the one it will replace (or in the temp dir for stdout spooling), removed
/// unless renamed.
struct Temporary {
    path: PathBuf,
    renamed: bool,
}

impl Temporary {
    fn beside(target: &Path) -> io::Result<(Self, File)> {
        let directory = match target.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let mut prefix = OsString::from(".");
        prefix.push(target.file_name().unwrap_or_else(|| OsStr::new("output")));
        prefix.push(".text-inspect-");
        Self::create_in(directory, &prefix, false)
    }

    fn in_temp_dir() -> io::Result<(Self, File)> {
        let directory = std::env::temp_dir();
        let prefix = OsString::from("text-inspect-stdout-");
        Self::create_in(&directory, &prefix, true)
    }

    fn create_in(directory: &Path, prefix: &OsStr, readable: bool) -> io::Result<(Self, File)> {
        #[cfg(not(target_os = "wasi"))]
        let pid = std::process::id();
        #[cfg(target_os = "wasi")]
        let pid = 0u32;
        for attempt in 0..100u32 {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let mut candidate = OsString::from(prefix);
            candidate.push(format!("{pid}-{seq}-{attempt}"));
            let path = directory.join(candidate);
            match OpenOptions::new()
                .read(readable)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => {
                    return Ok((
                        Self {
                            path,
                            renamed: false,
                        },
                        file,
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    fn write(&self, bytes: &[u8], permissions: Option<fs::Permissions>) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&self.path)?;
        file.write_all(bytes)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()
    }

    fn rename_over(mut self, target: &Path) -> io::Result<()> {
        fs::rename(&self.path, target)?;
        self.renamed = true;
        #[cfg(unix)]
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            // Make the rename itself durable where the platform allows it.
            let _ = File::open(parent).and_then(|directory| directory.sync_all());
        }
        Ok(())
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.renamed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = PathBuf::from("target")
                .join(format!("write-unit-{label}-{}-{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn has_temp(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".text-inspect-")
        })
    }

    #[test]
    fn staged_file_drops_temp_and_publishes_atomically() {
        let dir = TestDir::new("file");
        let dst = dir.0.join("out.txt");
        let big = vec![b'a'; STAGE_SPILL_BYTES + 123];

        // Dropping before finish leaves neither target nor temp file.
        {
            let mut w = StagedWriter::new_file(dst.as_os_str(), false);
            w.write_bytes(&big).unwrap();
            assert!(has_temp(&dir.0));
        }
        assert!(!dst.exists());
        assert!(!has_temp(&dir.0));

        // Finishing publishes exact bytes and removes temp.
        let mut w = StagedWriter::new_file(dst.as_os_str(), false);
        w.write_bytes(&big).unwrap();
        assert_eq!(w.finish_file().ok(), Some(big.len() as u64));
        assert_eq!(fs::read(&dst).unwrap(), big);
        assert!(!has_temp(&dir.0));

        // Non-overwrite refuses existing file without changing it.
        let mut w2 = StagedWriter::new_file(dst.as_os_str(), false);
        w2.write_bytes(&big).unwrap();
        assert!(w2.finish_file().is_err());
        assert!(!has_temp(&dir.0));
    }

    /// Off Unix the build cannot see a file's other names, so --in-place refuses before reading.
    #[cfg(not(unix))]
    #[test]
    fn in_place_refuses_off_unix() {
        let dir = TestDir::new("in-place-refused");
        let path = dir.0.join("data.txt");
        fs::write(&path, b"x").unwrap();
        let refusal = open_in_place(path.as_os_str()).err().map(|err| err.message);
        assert!(
            refusal
                .as_deref()
                .is_some_and(|message| message.contains("cannot see a file's other names")),
            "{refusal:?}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"x");
    }

    #[cfg(unix)]
    #[test]
    fn staged_in_place_preserves_unchanged_and_detects_concurrent_edit() {
        let dir = TestDir::new("in-place");
        let path = dir.0.join("data.txt");
        let original = vec![b'x'; STAGE_SPILL_BYTES + 50];
        fs::write(&path, &original).unwrap();
        let mut orig_hash = Sha256::new();
        orig_hash.update(&original);
        let orig_sha = orig_hash.finalize();
        let mut verify_buf = vec![0u8; 64 * 1024];

        // Unchanged output preserves inode and mtime.
        let before_id = Identity::of(&fs::metadata(&path).unwrap());
        let (_, guard) = open_in_place(path.as_os_str()).unwrap();
        let mut w = StagedWriter::new_in_place(path.as_os_str(), guard);
        w.write_bytes(&original).unwrap();
        assert_eq!(
            w.finish_in_place(original.len() as u64, &orig_sha, &mut verify_buf)
                .ok(),
            Some(false)
        );
        assert_eq!(Identity::of(&fs::metadata(&path).unwrap()), before_id);
        assert!(!has_temp(&dir.0));

        // Concurrent modification causes refusal and leaves the modified file intact.
        let (_, guard2) = open_in_place(path.as_os_str()).unwrap();
        let mut w2 = StagedWriter::new_in_place(path.as_os_str(), guard2);
        let mut replacement = original.clone();
        replacement[0] = b'y';
        w2.write_bytes(&replacement).unwrap();
        let mut external = original.clone();
        external[1] = b'z';
        fs::write(&path, &external).unwrap();
        let err = w2
            .finish_in_place(original.len() as u64, &orig_sha, &mut verify_buf)
            .unwrap_err();
        assert!(err.message.contains("changed while it was checked"));
        assert_eq!(fs::read(&path).unwrap(), external);
        assert!(!has_temp(&dir.0));
    }

    #[test]
    fn serializer_handles_cross_chunk_crlf_bom_and_utf16() {
        let dir = TestDir::new("ser");
        let dst = dir.0.join("crlf.bin");
        let w = StagedWriter::new_file(dst.as_os_str(), true);
        let mut ser = StagedSerializer::new(w, InputEncoding::Utf16Le, true, u64::MAX, true);
        ser.write_utf8("a\r").ok().unwrap();
        ser.write_utf8("\nb\nc").ok().unwrap();
        let w = ser.into_writer().ok().unwrap();
        w.finish_file().ok().unwrap();
        let expected: Vec<u8> = "\u{FEFF}a\r\nb\r\nc"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(fs::read(&dst).unwrap(), expected);
    }

    #[test]
    fn serializer_enforces_output_limit() {
        let dir = TestDir::new("limit");
        let dst = dir.0.join("cap.txt");
        let w = StagedWriter::new_file(dst.as_os_str(), false);
        let mut ser = StagedSerializer::new(w, InputEncoding::Utf8, true, 4, false);
        assert!(matches!(
            ser.write_utf8("a\nb\nc"),
            Err(StageError::Capacity(OperationError::Capacity {
                resource: Resource::Output,
                limit: 4
            }))
        ));
        assert!(!dst.exists());
        assert!(!has_temp(&dir.0));
    }

    #[test]
    fn serializer_flushes_scratch_boundaries_and_tracks_lengths() {
        let dir = TestDir::new("ser-flush");

        // Exact output_limit equality succeeds.
        let exact_dst = dir.0.join("exact.txt");
        let mut ser = StagedSerializer::new(
            StagedWriter::new_file(exact_dst.as_os_str(), false),
            InputEncoding::Utf8,
            false,
            5,
            false,
        );
        ser.write_utf8("hello").ok().unwrap();
        assert_eq!(ser.emitted_bytes(), 5);
        assert_eq!(ser.utf8_crlf_len(), 5);
        ser.into_writer().ok().unwrap().finish_file().ok().unwrap();
        assert_eq!(fs::read(&exact_dst).unwrap(), b"hello");

        // UTF-8 with CRLF crossing the 4096-byte scratch buffer.
        let utf8_dst = dir.0.join("utf8-crlf.txt");
        let mut ser = StagedSerializer::new(
            StagedWriter::new_file(utf8_dst.as_os_str(), true),
            InputEncoding::Utf8,
            true,
            u64::MAX,
            false,
        );
        let utf8_in = format!("{}\n\u{00E9}\n", "a".repeat(4095));
        ser.write_utf8(&utf8_in).ok().unwrap();
        let expected_utf8 = utf8_in.replace('\n', "\r\n");
        assert_eq!(ser.emitted_bytes(), expected_utf8.len() as u64);
        assert_eq!(ser.utf8_crlf_len(), expected_utf8.len() as u64);
        ser.into_writer().ok().unwrap().finish_file().ok().unwrap();
        assert_eq!(fs::read(&utf8_dst).unwrap(), expected_utf8.as_bytes());

        // UTF-16LE and UTF-16BE with CRLF and surrogate pairs crossing the 4096-byte scratch.
        for (name, enc) in [
            ("le.bin", InputEncoding::Utf16Le),
            ("be.bin", InputEncoding::Utf16Be),
        ] {
            let dst = dir.0.join(name);
            let mut ser = StagedSerializer::new(
                StagedWriter::new_file(dst.as_os_str(), true),
                enc,
                true,
                u64::MAX,
                false,
            );
            let text = format!("{}\n{}\u{1F600}\n", "b".repeat(2047), "c".repeat(2046));
            ser.write_utf8(&text).ok().unwrap();
            let expanded = text.replace('\n', "\r\n");
            let expected: Vec<u8> = expanded
                .encode_utf16()
                .flat_map(|u| match enc {
                    InputEncoding::Utf16Le => u.to_le_bytes(),
                    _ => u.to_be_bytes(),
                })
                .collect();
            assert_eq!(ser.emitted_bytes(), expected.len() as u64);
            assert_eq!(ser.utf8_crlf_len(), expanded.len() as u64);
            ser.into_writer().ok().unwrap().finish_file().ok().unwrap();
            assert_eq!(fs::read(&dst).unwrap(), expected);
        }
    }

    #[test]
    fn verify_file_hash_detects_length_and_content_changes() {
        let dir = TestDir::new("verify-hash");
        let path = dir.0.join("f.bin");
        let data = b"abcdef";
        fs::write(&path, data).unwrap();
        let id = Identity::of(&fs::metadata(&path).unwrap());
        let mut h = Sha256::new();
        h.update(data);
        let sha = h.finalize();
        let mut buf = [0u8; 4];

        assert!(verify_file_hash(
            &path,
            id,
            data.len() as u64,
            &sha,
            &mut buf
        ));
        // Wrong expected length (shorter & longer).
        assert!(!verify_file_hash(&path, id, 5, &sha, &mut buf));
        assert!(!verify_file_hash(&path, id, 7, &sha, &mut buf));
        // Same length, flipped byte.
        let mut bad_sha = sha;
        bad_sha[0] ^= 1;
        assert!(!verify_file_hash(
            &path,
            id,
            data.len() as u64,
            &bad_sha,
            &mut buf
        ));
    }

    #[test]
    fn check_destination_and_to_file_reject_unsafe_targets() {
        let dir = TestDir::new("dest");
        let input = dir.0.join("in.txt");
        let existing = dir.0.join("out.txt");
        let subdir = dir.0.join("sub");
        fs::write(&input, b"abc").unwrap();
        fs::write(&existing, b"old").unwrap();
        fs::create_dir(&subdir).unwrap();

        // Directory refused.
        assert!(
            check_destination("-o", subdir.as_os_str(), true, input.as_os_str(), "same")
                .is_err_and(|e| e.contains("is a directory"))
        );
        // Existing without --overwrite refused.
        assert!(
            check_destination("-o", existing.as_os_str(), false, input.as_os_str(), "same")
                .is_err_and(|e| e.contains("--overwrite"))
        );
        // Same file as input refused.
        assert!(
            check_destination("-o", input.as_os_str(), true, input.as_os_str(), "is input")
                .is_err_and(|e| e.contains("is input"))
        );
        // to_file refuses existing without overwrite and succeeds with overwrite.
        assert!(
            to_file(existing.as_os_str(), b"new", false)
                .is_err_and(|e| e.message.contains("--overwrite"))
        );
        assert_eq!(fs::read(&existing).unwrap(), b"old");
        to_file(existing.as_os_str(), b"new", true).ok().unwrap();
        assert_eq!(fs::read(&existing).unwrap(), b"new");
        // Temporary::create_in retries past an existing collision.
        let pid = std::process::id();
        let next_seq = TEMP_SEQ.load(Ordering::Relaxed);
        let collider = dir.0.join(format!("p-{pid}-{next_seq}-0"));
        fs::write(&collider, b"keep").unwrap();
        let (temp, _) = Temporary::create_in(&dir.0, OsStr::new("p-"), false).unwrap();
        assert_ne!(temp.path, collider);
        drop(temp);
        assert_eq!(fs::read(&collider).unwrap(), b"keep");
    }

    #[cfg(unix)]
    #[test]
    fn check_destination_and_in_place_enforce_unix_links_and_identity() {
        let dir = TestDir::new("dest-unix");
        let input = dir.0.join("in.txt");
        let link = dir.0.join("in-hardlink.txt");
        let sym = dir.0.join("sym.txt");
        fs::write(&input, b"abc").unwrap();
        fs::hard_link(&input, &link).unwrap();
        std::os::unix::fs::symlink(&input, &sym).unwrap();

        let id_in = Identity::of(&fs::metadata(&input).unwrap());
        let id_link = Identity::of(&fs::metadata(&link).unwrap());
        assert!(id_in.same_file(id_link));

        assert!(
            check_destination("-o", sym.as_os_str(), true, input.as_os_str(), "same")
                .is_err_and(|e| e.contains("symbolic link"))
        );
        assert!(
            check_destination("-o", link.as_os_str(), true, input.as_os_str(), "is input")
                .is_err_and(|e| e.contains("is input"))
        );
        let other = dir.0.join("other.txt");
        fs::write(&other, b"xyz").unwrap();
        let id_other = Identity::of(&fs::metadata(&other).unwrap());
        assert!(!id_in.same_file(id_other));
        assert!(
            check_destination("-o", link.as_os_str(), true, other.as_os_str(), "same")
                .is_err_and(|e| e.contains("hard links"))
        );

        // verify_file_hash detects inode change even when bytes are identical.
        let mut h = Sha256::new();
        h.update(b"abc");
        let sha = h.finalize();
        let mut buf = [0u8; 8];
        assert!(!verify_file_hash(&other, id_in, 3, &sha, &mut buf));

        // in_place replaces when unchanged and refuses when modified concurrently.
        in_place(other.as_os_str(), b"xyz", id_other, b"XYZ")
            .ok()
            .unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"XYZ");
        let id_new = Identity::of(&fs::metadata(&other).unwrap());
        assert!(
            in_place(other.as_os_str(), b"xyz", id_new, b"BAD")
                .is_err_and(|e| e.message.contains("changed while it was checked"))
        );
        assert_eq!(fs::read(&other).unwrap(), b"XYZ");
    }
}
