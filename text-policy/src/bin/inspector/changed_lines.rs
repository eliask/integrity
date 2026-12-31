//! `--changed-lines DIFF`: the files a unified diff changes and the lines it adds to each, so a
//! check of a change fails only on what the change added. Each file is still checked whole, so
//! rules that read context see the lines around a change; only the findings are filtered.
//!
//! The diff is what `git diff` writes, with any number of context lines: a `+++ b/PATH` header
//! per file and `@@ -A,B +C,D @@` hunks. Line numbers count LF-ended lines, as git and the
//! reports both do, so a CRLF file and a lone CR need nothing special.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::ops::Range;

use super::{CliError, Problem, quote};

/// One file of the diff with at least one added line, and the lines added, as half-open ranges
/// of one-based line numbers in the file after the change, in order and never adjacent; or a
/// file the diff changes that the check leaves out, with why, so the report can name it.
pub(super) struct ChangedFile {
    pub(super) path: OsString,
    pub(super) added: Vec<Range<u64>>,
    /// The bytes of each added line, in order, each ending in LF: what the file must hold on
    /// those lines for the check to judge the change the diff describes.
    pub(super) added_text: Vec<u8>,
    /// Why the file is not checked: the diff records it as a symbolic link, whose lines are the
    /// name it points to, or as a submodule, whose one line names a commit of another
    /// repository.
    pub(super) left_out: Option<&'static str>,
    /// For a rename or a copy, the name the content had before it, and whether it was a copy.
    pub(super) from: Option<(OsString, bool)>,
    /// Whether the change gives the file its name: a new file, a rename or a copy.
    pub(super) new_name: bool,
    /// git diff records the file as binary, so it has no lines: the check probes it as
    /// `--skip-binary` does and, when it is text, judges every line.
    pub(super) binary: bool,
    /// Why every line counts as added, when the diff's lines do not cover what the change
    /// brings: set for a binary entry, and for a rename or copy out of another verdict source.
    pub(super) whole: Option<String>,
}

/// Why a file the diff changes is not checked.
pub(super) const SYMLINK: &str =
    "a symbolic link, whose lines in the diff are the name it points to";
const SUBMODULE: &str = "a submodule, whose changed line names a commit of another repository";
/// Why a binary entry that reads as text is judged on every line.
pub(super) const BINARY_TEXT: &str =
    "git diff records it as binary, so it has no lines, and it reads as text";

impl ChangedFile {
    /// Whether any line from `first` to `last`, inclusive, is an added line.
    pub(super) fn touches(&self, first: u64, last: u64) -> bool {
        if self.whole.is_some() {
            return true;
        }
        let at = self.added.partition_point(|range| range.end <= first);
        self.added.get(at).is_some_and(|range| range.start <= last)
    }

    /// Whether an added line comes at or after line `line`.
    pub(super) fn adds_from(&self, line: u64) -> bool {
        self.whole.is_some() || self.added.last().is_some_and(|range| range.end > line)
    }

    /// The first added line whose bytes in `file` differ from the diff's, a trailing CR on
    /// either side aside, or that `file` does not reach: where the file is not the diff's
    /// result, as when the base is checked out or the file was edited after the diff.
    pub(super) fn differs(&self, file: impl Read) -> io::Result<Option<u64>> {
        let mut reader = BufReader::new(file);
        let mut wanted = self.added_text.split(|&b| b == b'\n');
        let mut line = Vec::new();
        let mut number = 0u64;
        for range in &self.added {
            while number + 1 < range.start {
                line.clear();
                if reader.read_until(b'\n', &mut line)? == 0 {
                    return Ok(Some(range.start));
                }
                number += 1;
            }
            for at in range.clone() {
                line.clear();
                let read = reader.read_until(b'\n', &mut line)?;
                number += 1;
                let bare = |text: &[u8]| -> Vec<u8> {
                    let text = text.strip_suffix(b"\n").unwrap_or(text);
                    text.strip_suffix(b"\r").unwrap_or(text).to_vec()
                };
                let expected = wanted.next().unwrap_or_default();
                if read == 0 || bare(&line) != bare(expected) {
                    return Ok(Some(at));
                }
            }
        }
        Ok(None)
    }
}

/// The files a diff changes and whether it was empty, which the summary says.
pub(super) struct Changes {
    pub(super) files: Vec<ChangedFile>,
    pub(super) empty: bool,
}

/// The files `diff` changes, in the order it names them, leaving out files it deletes and files
/// with no added line, such as a mode change. A rename or copy is kept with the name it came
/// from, so the batch can tell whether its content changed verdict source. A file it records as
/// binary is kept to be probed, and a submodule (a gitlink, mode 160000), whose one changed line
/// names a commit of another repository rather than text in this one, comes with why it is not
/// checked. Input that is not a unified diff is refused, so no file is left out silently.
pub(super) fn read(diff: &OsStr) -> Result<Changes, CliError> {
    let unreadable = |error: &io::Error| {
        CliError::from(Problem::io(
            format_args!("cannot read --changed-lines {}", quote(diff)),
            error,
        ))
    };
    let reader: Box<dyn Read> = if diff == "-" {
        Box::new(io::stdin())
    } else {
        Box::new(File::open(diff).map_err(|error| unreadable(&error))?)
    };
    parse(BufReader::new(reader)).map_err(|why| match why {
        Malformed::Io(error) => unreadable(&error),
        Malformed::At(line, what) => CliError::usage(format!(
            "--changed-lines {}: line {line}: {what}; give the output of git diff, such as git \
             diff -U0 --no-color origin/main...HEAD",
            quote(diff)
        )),
        Malformed::Prefix(line, what) => CliError::usage(format!(
            "--changed-lines {}: line {line}: {what}",
            quote(diff)
        )),
        Malformed::NotADiff(what) => CliError::usage(format!(
            "--changed-lines {}: {what}, so it is not a unified diff and no file would be \
             checked; give the output of git diff, such as git diff -U0 --no-color \
             origin/main...HEAD",
            quote(diff)
        )),
    })
}

enum Malformed {
    Io(io::Error),
    At(u64, String),
    /// The file names carry prefixes that cannot be told from a directory.
    Prefix(u64, String),
    /// The input holds no file header, or colour escapes before one.
    NotADiff(&'static str),
}

/// A hunk header's start and count, `C,D` or `C` alone for a count of one.
fn range_of(text: &str) -> Option<(u64, u64)> {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

/// `@@ -A,B +C,D @@`: the lines the hunk removes and adds, and the first line after the change.
fn hunk_header(line: &[u8]) -> Option<(u64, u64, u64)> {
    let text = std::str::from_utf8(line.strip_prefix(b"@@ -")?).ok()?;
    let (old, rest) = text.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let (_, removed) = range_of(old)?;
    let (start, added) = range_of(new)?;
    Some((removed, added, start))
}

/// A path as git writes it in a header: as it is, or in double quotes with C escapes when it
/// holds a control character, a quote, a backslash or, by default, a byte above 0x7F.
fn unquote(raw: &[u8]) -> Option<Vec<u8>> {
    let Some(inner) = raw
        .strip_prefix(b"\"")
        .and_then(|rest| rest.strip_suffix(b"\""))
    else {
        return Some(raw.to_vec());
    };
    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        out.push(match bytes.next()? {
            b'a' => 0x07,
            b'b' => 0x08,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 0x0B,
            b'f' => 0x0C,
            b'r' => b'\r',
            digit @ b'0'..=b'7' => {
                let mut value = u32::from(digit - b'0');
                for _ in 0..2 {
                    let next = bytes.next()?;
                    if !(b'0'..=b'7').contains(&next) {
                        return None;
                    }
                    value = value * 8 + u32::from(next - b'0');
                }
                u8::try_from(value).ok()?
            }
            other => other,
        });
    }
    Some(out)
}

#[cfg(unix)]
fn os_path(bytes: Vec<u8>) -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt;
    Some(OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn os_path(bytes: Vec<u8>) -> Option<OsString> {
    String::from_utf8(bytes).ok().map(OsString::from)
}

/// The prefixes git writes before the two names of a file: `a/` and `b/` by default, and with
/// `diff.mnemonicPrefix` `c/`, `i/`, `o/` or `w/`, for a commit, the index, an object or the
/// working tree. With `--no-prefix` there are none.
const PREFIXES: [&[u8]; 6] = [b"a/", b"b/", b"c/", b"i/", b"o/", b"w/"];

/// Each way to split `OLD SEP NEW`, as a `diff --git` line or a `Binary files` line gives the
/// two names, each perhaps quoted, into the two names. A name can hold the separator.
fn splits(names: &[u8], separator: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut found = Vec::new();
    for at in 0..names.len() {
        let (old, rest) = names.split_at(at);
        let Some(new) = rest.strip_prefix(separator) else {
            continue;
        };
        if let (Some(old), Some(new)) = (unquote(old), unquote(new)) {
            found.push((old, new));
        }
    }
    found
}

/// The first segment of `name`, with its slash, and the rest.
fn first_segment(name: &[u8]) -> Option<(&[u8], &[u8])> {
    let slash = name.iter().position(|&b| b == b'/')?;
    Some((name.get(..=slash)?, name.get(slash + 1..)?))
}

/// The prefixes of a `diff --git` line's names and the file's name without them, when the two
/// names are one file's: the same name, as with `--no-prefix`, or the same after their first
/// segments. A rename gives none, and its `rename to` line names the file.
fn git_names(names: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let candidates = splits(names, b" ");
    if let Some((_, new)) = candidates.iter().find(|(old, new)| old == new) {
        return Some((Vec::new(), Vec::new(), new.clone()));
    }
    candidates.iter().find_map(|(old, new)| {
        let (old_prefix, old_rest) = first_segment(old)?;
        let (new_prefix, new_rest) = first_segment(new)?;
        (old_rest == new_rest)
            .then(|| (old_prefix.to_vec(), new_prefix.to_vec(), new_rest.to_vec()))
    })
}

/// What a file's header has said so far.
#[derive(Default)]
struct Section {
    /// The name after the change, without its prefix; none when the change deletes the file.
    path: Option<Vec<u8>>,
    added: Vec<Range<u64>>,
    added_text: Vec<u8>,
    /// The `diff --git` line's prefixes and name, when its two names are one file's.
    git: Option<(Vec<u8>, Vec<u8>, Vec<u8>)>,
    /// `rename from`/`copy from` and whether it was a copy, and `rename to`/`copy to`.
    from: Option<(Vec<u8>, bool)>,
    to: Option<Vec<u8>>,
    /// The header records a new file, a symbolic link, a submodule, a binary file, a deletion.
    new_file: bool,
    symlink: bool,
    gitlink: bool,
    binary: bool,
    deleted: bool,
    /// A `+++` line has named the file after the change, which may be /dev/null.
    named: bool,
}

impl Section {
    /// The prefix the name after the change carries, from the `diff --git` line: none when the
    /// line gave no prefixes, as for a rename, or an error naming a prefix this cannot strip.
    fn new_prefix(&self) -> Result<Option<&[u8]>, String> {
        let Some((old, new, _)) = &self.git else {
            return Ok(None);
        };
        let known = |prefix: &[u8]| prefix.is_empty() || PREFIXES.contains(&prefix);
        if !known(old) || !known(new) {
            return Err(format!(
                "the file names carry the prefixes {} and {}, which --src-prefix and \
                 --dst-prefix or diff.srcPrefix and diff.dstPrefix set, so they cannot be told \
                 from a directory; write the diff with git diff --default-prefix",
                String::from_utf8_lossy(old),
                String::from_utf8_lossy(new)
            ));
        }
        Ok(Some(new))
    }

    fn finish(self, number: u64) -> Result<Option<ChangedFile>, Malformed> {
        if self.deleted && self.to.is_none() {
            return Ok(None);
        }
        let Some(name) = self.to.or(self.path) else {
            return Ok(None);
        };
        let not_utf8 = || Malformed::At(number, "a file name is not UTF-8".into());
        let path = os_path(name).ok_or_else(not_utf8)?;
        let from = match self.from {
            Some((name, copy)) => Some((os_path(name).ok_or_else(not_utf8)?, copy)),
            None => None,
        };
        let mut file = ChangedFile {
            path,
            added: self.added,
            added_text: self.added_text,
            left_out: None,
            new_name: self.new_file || from.is_some(),
            from,
            binary: self.binary,
            whole: self.binary.then(|| BINARY_TEXT.to_owned()),
        };
        if self.gitlink {
            file.left_out = Some(SUBMODULE);
            file.added.clear();
            file.added_text.clear();
            file.binary = false;
            file.whole = None;
        } else if self.symlink {
            file.left_out = Some(SYMLINK);
        }
        let keep =
            !file.added.is_empty() || file.left_out.is_some() || file.binary || file.from.is_some();
        Ok(keep.then_some(file))
    }
}

fn parse(mut reader: impl BufRead) -> Result<Changes, Malformed> {
    let mut files: Vec<ChangedFile> = Vec::new();
    let mut section = Section::default();
    // Whether any file header came, and whether the input holds any byte at all.
    let (mut headers, mut empty) = (false, true);
    // The lines left in the hunk being read, before and after the change, and the number of the
    // next line after it.
    let (mut old_left, mut new_left, mut next) = (0u64, 0u64, 0u64);
    let mut buffer = Vec::new();
    let mut number = 0u64;
    loop {
        buffer.clear();
        if reader
            .read_until(b'\n', &mut buffer)
            .map_err(Malformed::Io)?
            == 0
        {
            break;
        }
        empty = false;
        number += 1;
        let line = buffer.strip_suffix(b"\n").unwrap_or(&buffer);
        if old_left > 0 || new_left > 0 {
            match line.first() {
                Some(b'+') => {
                    section
                        .added_text
                        .extend_from_slice(line.get(1..).unwrap_or_default());
                    section.added_text.push(b'\n');
                    match section.added.last_mut() {
                        Some(range) if range.end == next => range.end += 1,
                        _ => section.added.push(next..next + 1),
                    }
                    new_left = new_left.saturating_sub(1);
                    next += 1;
                }
                Some(b' ') => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    next += 1;
                }
                Some(b'-') => old_left = old_left.saturating_sub(1),
                Some(b'\\') => {}
                // An empty context line, as some tools write it.
                None => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    next += 1;
                }
                Some(_) => {
                    return Err(Malformed::At(
                        number,
                        "a hunk ends before its line counts say it does".to_owned(),
                    ));
                }
            }
            continue;
        }
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if !headers && line.contains(&0x1B) {
            return Err(Malformed::NotADiff(
                "it holds colour escape sequences (ESC) before any file header, as git diff \
                 writes with color.diff=always or --color",
            ));
        }
        if line.starts_with(b"diff --cc ") || line.starts_with(b"diff --combined ") {
            return Err(Malformed::At(
                number,
                "a combined diff of a merge, which has no single line numbering".to_owned(),
            ));
        }
        let mode_line = line.starts_with(b"index ")
            || line.starts_with(b"new file mode ")
            || line.starts_with(b"new mode ");
        if line.starts_with(b"diff ") {
            if let Some(file) = std::mem::take(&mut section).finish(number)? {
                files.push(file);
            }
            if let Some(names) = line.strip_prefix(b"diff --git ") {
                headers = true;
                section.git = git_names(names);
            }
        } else if let Some(name) = line.strip_prefix(b"rename from ") {
            section.from = Some((unquote(name).unwrap_or_default(), false));
        } else if let Some(name) = line.strip_prefix(b"copy from ") {
            section.from = Some((unquote(name).unwrap_or_default(), true));
        } else if let Some(name) = line
            .strip_prefix(b"rename to ")
            .or_else(|| line.strip_prefix(b"copy to "))
        {
            section.to = unquote(name);
        } else if line.starts_with(b"deleted file mode ") {
            section.deleted = true;
        } else if line.starts_with(b"Binary files ") || line == b"GIT binary patch" {
            // `Binary files a/x and b/x differ`, or with --binary a patch: the file after the
            // change, unless the diff deletes it.
            section.binary = true;
            if line.ends_with(b"/dev/null differ") {
                section.deleted = true;
            }
            if section.to.is_none() {
                section
                    .new_prefix()
                    .map_err(|why| Malformed::Prefix(number, why))?;
            }
            if section.path.is_none() {
                section.path = section.git.as_ref().map(|(_, _, name)| name.clone());
            }
        } else if mode_line && line.ends_with(b" 160000") {
            section.gitlink = true;
            section.new_file |= line.starts_with(b"new file mode ");
        } else if mode_line && line.ends_with(b" 120000") {
            section.symlink = true;
            section.new_file |= line.starts_with(b"new file mode ");
        } else if line.starts_with(b"new file mode ") {
            section.new_file = true;
        } else if let Some(raw) = line.strip_prefix(b"--- ") {
            if section.named {
                // Output of diff -u: one `---`/`+++` pair per file, with no `diff` line.
                if let Some(file) = std::mem::take(&mut section).finish(number)? {
                    files.push(file);
                }
            }
            // A tab may follow the name, as diff -u writes a date there.
            let raw = raw.split(|&b| b == b'\t').next().unwrap_or(raw);
            if raw == b"/dev/null" {
                section.new_file = true;
            }
        } else if let Some(raw) = line.strip_prefix(b"+++ ") {
            if section.named
                && let Some(file) = std::mem::take(&mut section).finish(number)?
            {
                files.push(file);
            }
            headers = true;
            section.named = true;
            let raw = raw.split(|&b| b == b'\t').next().unwrap_or(raw);
            if raw == b"/dev/null" {
                section.deleted = true;
                continue;
            }
            let name = unquote(raw)
                .ok_or_else(|| Malformed::At(number, "a quoted file name is malformed".into()))?;
            let prefix = match section.to {
                Some(_) => None,
                None => section
                    .new_prefix()
                    .map_err(|why| Malformed::Prefix(number, why))?,
            };
            let name = match (prefix, &section.to) {
                // A rename or copy names the file without a prefix.
                (_, Some(to)) => to.clone(),
                (Some(prefix), None) => name
                    .strip_prefix(prefix)
                    .map_or(name.clone(), <[u8]>::to_vec),
                // Output of diff -u, or a rename's header: git's default prefix, if any.
                (None, None) => name
                    .strip_prefix(b"b/")
                    .map_or(name.clone(), <[u8]>::to_vec),
            };
            section.path = Some(name);
        } else if line.starts_with(b"@@ ") {
            let Some((removed, added, start)) = hunk_header(line) else {
                return Err(Malformed::At(
                    number,
                    "a hunk header is malformed".to_owned(),
                ));
            };
            if !section.named {
                return Err(Malformed::At(
                    number,
                    "a hunk comes before any +++ file header".to_owned(),
                ));
            }
            (old_left, new_left, next) = (removed, added, start);
        }
    }
    if old_left > 0 || new_left > 0 {
        return Err(Malformed::At(
            number,
            "the diff ends inside a hunk, so it may be cut short".to_owned(),
        ));
    }
    if !empty && !headers {
        return Err(Malformed::NotADiff(
            "it holds no diff --git or +++ file header, as git diff --stat or --name-only \
             output or a file given by mistake does not",
        ));
    }
    if let Some(file) = section.finish(number)? {
        files.push(file);
    }
    Ok(Changes { files, empty })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::single_range_in_vec_init,
        clippy::indexing_slicing,
        clippy::type_complexity
    )]

    use super::*;

    fn files(diff: &str) -> Vec<ChangedFile> {
        parse(diff.as_bytes()).ok().unwrap().files
    }

    fn lines(diff: &str) -> Vec<(String, Vec<Range<u64>>, bool)> {
        files(diff)
            .into_iter()
            .map(|file| {
                (
                    file.path.to_string_lossy().into_owned(),
                    file.added,
                    file.left_out.is_some(),
                )
            })
            .collect()
    }

    fn refusal(diff: &[u8]) -> String {
        match parse(diff) {
            Err(Malformed::At(_, why) | Malformed::Prefix(_, why)) => why,
            Err(Malformed::NotADiff(why)) => why.to_owned(),
            _ => String::new(),
        }
    }

    #[test]
    fn added_lines_come_from_hunks_with_or_without_context() {
        let diff = "diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n\
                    @@ -3,0 +4,2 @@\n+x\n+y\n@@ -9 +11 @@\n-old\n+new\n\
                    diff --git a/c.rs b/c.rs\n--- a/c.rs\n+++ b/c.rs\n@@ -1,3 +1,4 @@\n a\n-b\n+B\n+++C\n c\n\
                    \\ No newline at end of file\n";
        assert_eq!(
            lines(diff),
            vec![
                ("a.rs".to_owned(), vec![4..6, 11..12], false),
                ("c.rs".to_owned(), vec![2..4], false),
            ]
        );
        assert_eq!(files(diff)[0].added_text, b"x\ny\nnew\n");
    }

    #[test]
    fn deletions_renames_mode_changes_and_links_are_told_apart() {
        let diff = "diff --git a/gone b/gone\ndeleted file mode 100644\n--- a/gone\n+++ /dev/null\n\
                    @@ -1 +0,0 @@\n-x\n\
                    diff --git a/old b/new\nsimilarity index 100%\nrename from old\nrename to new\n\
                    diff --git a/m b/m\nold mode 100644\nnew mode 100755\n\
                    diff --git a/l b/l\nnew file mode 120000\n--- /dev/null\n+++ b/l\n@@ -0,0 +1 @@\n+target\n\
                    \\ No newline at end of file\n\
                    diff --git \"a/t\\303\\251 x\" \"b/t\\303\\251 x\"\n--- \"a/t\\303\\251 x\"\n\
                    +++ \"b/t\\303\\251 x\"\r\n@@ -1 +1 @@\r\n-a\r\n+b\r\n";
        assert_eq!(
            lines(diff),
            vec![
                ("new".to_owned(), vec![], false),
                ("l".to_owned(), vec![1..2], true),
                ("t\u{00E9} x".to_owned(), vec![1..2], false),
            ]
        );
        let found = files(diff);
        assert_eq!(
            found[0]
                .from
                .as_ref()
                .map(|(name, copy)| (name.to_str(), *copy)),
            Some((Some("old"), false))
        );
        assert!(found[0].new_name && found[1].new_name && !found[2].new_name);
    }

    #[test]
    fn a_rename_or_copy_with_edits_keeps_its_old_name() {
        let diff = "diff --git a/fixtures/top.txt b/src/evil.rs\nsimilarity index 90%\n\
                    rename from fixtures/top.txt\nrename to src/evil.rs\nindex 1..2 100644\n\
                    --- a/fixtures/top.txt\n+++ b/src/evil.rs\n@@ -2 +2 @@\n-a\n+b\n\
                    diff --git a/x.rs b/y.rs\nsimilarity index 100%\ncopy from x.rs\ncopy to y.rs\n";
        let found = files(diff);
        let named: Vec<(&str, Option<(&str, bool)>, Vec<Range<u64>>)> = found
            .iter()
            .map(|file| {
                (
                    file.path.to_str().unwrap(),
                    file.from
                        .as_ref()
                        .map(|(name, copy)| (name.to_str().unwrap(), *copy)),
                    file.added.clone(),
                )
            })
            .collect();
        assert_eq!(
            named,
            [
                ("src/evil.rs", Some(("fixtures/top.txt", false)), vec![2..3]),
                ("y.rs", Some(("x.rs", true)), vec![]),
            ]
        );
    }

    #[test]
    fn a_submodule_commit_is_no_changed_file() {
        // The submodule bump of TypeScript 988210480d4d87b1de176a28974ef4a7292ab4d1, then a
        // submodule added, then an ordinary file.
        let diff = "diff --git a/tsc/_submodules/TypeScript b/tsc/_submodules/TypeScript\n\
                    index 4d4f005c854..5848bc5157b 160000\n\
                    --- a/tsc/_submodules/TypeScript\n+++ b/tsc/_submodules/TypeScript\n\
                    @@ -1 +1 @@\n-Subproject commit 4d4f005c8541e0255a9d8791205fdce326e462bc\n\
                    +Subproject commit 5848bc5157b22ff7f4e3369f4645a514a433b15f\n\
                    diff --git a/vendor/lib b/vendor/lib\nnew file mode 160000\n\
                    index 0000000..1234567\n--- /dev/null\n+++ b/vendor/lib\n\
                    @@ -0,0 +1 @@\n+Subproject commit 1234567890123456789012345678901234567890\n\
                    diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n\
                    @@ -1 +1 @@\n-x\n+y\n";
        assert_eq!(
            lines(diff),
            [
                ("tsc/_submodules/TypeScript".to_owned(), vec![], true),
                ("vendor/lib".to_owned(), vec![], true),
                ("a.rs".to_owned(), vec![1..2], false)
            ]
        );
    }

    #[test]
    fn a_binary_file_is_kept_to_be_probed() {
        let diff = "diff --git a/nul_bidi.c b/nul_bidi.c\nnew file mode 100644\n\
                    index 0000000..1234567\nBinary files /dev/null and b/nul_bidi.c differ\n\
                    diff --git a/x and y.png b/x and y.png\nindex 1..2 100644\n\
                    Binary files a/x and y.png and b/x and y.png differ\n\
                    diff --git a/gone.png b/gone.png\ndeleted file mode 100644\n\
                    Binary files a/gone.png and /dev/null differ\n\
                    diff --git \"a/t\\303\\251.bin\" \"b/t\\303\\251.bin\"\nindex 1..2 100644\n\
                    GIT binary patch\nliteral 3\nKcmZ>Y%KQZY\n\nliteral 3\nKcmZ>Y%KQZY\n\n\
                    diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-x\n+y\n";
        let named: Vec<(String, bool, bool)> = files(diff)
            .iter()
            .map(|file| {
                (
                    file.path.to_string_lossy().into_owned(),
                    file.binary,
                    file.touches(1, 1) && file.touches(500, 500),
                )
            })
            .collect();
        assert_eq!(
            named,
            [
                ("nul_bidi.c".to_owned(), true, true),
                ("x and y.png".to_owned(), true, true),
                ("t\u{00E9}.bin".to_owned(), true, true),
                ("a.rs".to_owned(), false, false),
            ]
        );
    }

    #[test]
    fn mnemonic_prefixes_are_read_and_others_are_named() {
        let diff = "diff --git i/a.rs w/a.rs\nindex 1..2 100644\n--- i/a.rs\n+++ w/a.rs\n\
                    @@ -1 +1 @@\n-x\n+y\n\
                    diff --git c/b.rs i/b.rs\n--- c/b.rs\n+++ i/b.rs\n@@ -1 +1 @@\n-x\n+y\n\
                    diff --git src/c.rs src/c.rs\n--- src/c.rs\n+++ src/c.rs\n@@ -1 +1 @@\n-x\n+y\n";
        let names: Vec<String> = files(diff)
            .iter()
            .map(|file| file.path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.rs", "b.rs", "src/c.rs"]);
        let custom =
            b"diff --git old/a.rs new/a.rs\n--- old/a.rs\n+++ new/a.rs\n@@ -1 +1 @@\n-x\n+y\n";
        assert!(
            refusal(custom).contains("prefixes old/ and new/"),
            "{}",
            refusal(custom)
        );
        // A rename without prefixes is no prefix.
        let renamed = "diff --git src/f lib/f\nsimilarity index 90%\nrename from src/f\n\
                       rename to lib/f\n--- src/f\n+++ lib/f\n@@ -1 +1 @@\n-x\n+y\n";
        assert_eq!(lines(renamed), [("lib/f".to_owned(), vec![1..2], false)]);
    }

    #[test]
    fn input_that_is_not_a_diff_is_refused() {
        assert!(refusal(b" a.rs | 2 +-\n 1 file changed\n").contains("no diff --git"));
        assert!(refusal(b"a.rs\nb.rs\n").contains("no diff --git"));
        assert!(refusal(b"fn main() {}\n").contains("no diff --git"));
        assert!(
            refusal(b"\x1b[1mdiff --git a/a b/a\x1b[m\n\x1b[1m+++ b/a\x1b[m\n").contains("colour")
        );
        let empty = parse(&b""[..]).ok().unwrap();
        assert!(empty.empty && empty.files.is_empty());
        // Only deletions: a diff, with no file to check.
        let deleted = parse(&b"diff --git a/x b/x\ndeleted file mode 100644\n"[..])
            .ok()
            .unwrap();
        assert!(!deleted.empty && deleted.files.is_empty());
    }

    #[test]
    fn a_file_that_is_not_the_diffs_result_is_found() {
        let found = files(
            "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,0 +2,2 @@\n+two\n+three\n\
             @@ -5 +7 @@\n-x\n+seven\r\n",
        );
        let file = &found[0];
        let check = |text: &str| file.differs(text.as_bytes()).unwrap();
        assert_eq!(check("one\ntwo\nthree\n4\n5\n6\nseven\r\n"), None);
        assert_eq!(check("one\r\ntwo\r\nthree\r\n4\n5\n6\nseven"), None);
        assert_eq!(check("one\ntwo\nTHREE\n4\n5\n6\nseven\n"), Some(3));
        assert_eq!(check("one\ntwo\nthree\n"), Some(7));
        assert_eq!(check("one\n"), Some(2));
    }

    #[test]
    fn a_line_touches_a_range_when_an_added_line_falls_in_it() {
        let mut file = ChangedFile {
            path: OsString::new(),
            added: vec![4..6, 11..12],
            added_text: Vec::new(),
            left_out: None,
            from: None,
            new_name: false,
            binary: false,
            whole: None,
        };
        assert!(!file.touches(1, 3));
        assert!(file.touches(3, 4));
        assert!(file.touches(5, 5));
        assert!(!file.touches(6, 10));
        assert!(file.touches(6, 11));
        assert!(!file.touches(12, 99));
        assert!(file.adds_from(11));
        assert!(!file.adds_from(12));
        file.whole = Some(String::new());
        assert!(file.touches(1, 3) && file.adds_from(99));
    }

    #[test]
    fn a_cut_or_combined_diff_is_refused() {
        assert!(parse(&b"+++ b/a\n@@ -1 +1,2 @@\n+x\n"[..]).is_err());
        assert!(parse(&b"diff --cc a\n"[..]).is_err());
        assert!(parse(&b"@@ -1 +1 @@\n+x\n"[..]).is_err());
    }
}
