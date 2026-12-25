//! Writing accepted text to a file: `-o PATH`, which never writes over a file unless asked to and
//! never over the input, and `--in-place`, which replaces one regular file atomically. Both write
//! only a complete accepted result, after the check has finished.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::{Problem, quote};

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
#[derive(Clone, Copy, PartialEq, Eq)]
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
        let temp = Temporary::beside(path).map_err(fail)?;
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
    let (bytes, metadata) = read_bounded(path, limit)
        .map_err(|error| Problem::io(format_args!("cannot read {}", quote(path)), &error))?;
    Ok((bytes, Identity::of(&metadata)))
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
    let temp = Temporary::beside(target).map_err(fail)?;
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

/// A new file beside the one it will replace, removed unless renamed.
struct Temporary {
    path: PathBuf,
    renamed: bool,
}

impl Temporary {
    fn beside(target: &Path) -> io::Result<Self> {
        let directory = match target.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let mut name = OsString::from(".");
        name.push(target.file_name().unwrap_or_else(|| OsStr::new("output")));
        name.push(".text-inspect-");
        // A counter rather than the process ID, which WASI lacks; create_new skips names in use.
        for attempt in 0..100 {
            let mut candidate = name.clone();
            candidate.push(attempt.to_string());
            let path = directory.join(candidate);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => {
                    return Ok(Self {
                        path,
                        renamed: false,
                    });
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
