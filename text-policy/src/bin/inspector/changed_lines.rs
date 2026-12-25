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
    /// Why the file is not checked: the diff records it as a symbolic link, whose lines are the
    /// name it points to, as binary, with no lines at all, or as a submodule, whose one line
    /// names a commit of another repository.
    pub(super) left_out: Option<&'static str>,
}

/// Why a file the diff changes is not checked.
pub(super) const SYMLINK: &str =
    "a symbolic link, whose lines in the diff are the name it points to";
const BINARY: &str = "git diff records it as binary, so it has no lines to check";
const SUBMODULE: &str = "a submodule, whose changed line names a commit of another repository";

impl ChangedFile {
    /// Whether any line from `first` to `last`, inclusive, is an added line.
    pub(super) fn touches(&self, first: u64, last: u64) -> bool {
        let at = self.added.partition_point(|range| range.end <= first);
        self.added.get(at).is_some_and(|range| range.start <= last)
    }

    /// Whether an added line comes at or after line `line`.
    pub(super) fn adds_from(&self, line: u64) -> bool {
        self.added.last().is_some_and(|range| range.end > line)
    }

    fn add(&mut self, line: u64) {
        match self.added.last_mut() {
            Some(range) if range.end == line => range.end += 1,
            _ => self.added.push(line..line + 1),
        }
    }
}

/// The files `diff` changes, in the order it names them, leaving out files it deletes and files
/// with no added line, such as a rename without edits or a mode change. A file it records as
/// binary, and a submodule (a gitlink, mode 160000), whose one changed line names a commit of
/// another repository rather than text in this one, come with why they are not checked.
pub(super) fn read(diff: &OsStr) -> Result<Vec<ChangedFile>, CliError> {
    let reader: Box<dyn Read> = if diff == "-" {
        Box::new(io::stdin())
    } else {
        Box::new(File::open(diff).map_err(|error| {
            CliError::io(format!(
                "cannot read --changed-lines {} ({error})",
                quote(diff)
            ))
        })?)
    };
    parse(BufReader::new(reader)).map_err(|why| match why {
        Malformed::Io(error) => CliError::from(Problem::io(
            format_args!("cannot read --changed-lines {}", quote(diff)),
            &error,
        )),
        Malformed::At(line, what) => CliError::usage(format!(
            "--changed-lines {}: line {line}: {what}; give the output of git diff, such as git \
             diff -U0 origin/main...HEAD",
            quote(diff)
        )),
    })
}

enum Malformed {
    Io(io::Error),
    At(u64, String),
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

/// The name after the change in `OLD SEP NEW`, as a `diff --git` line or a `Binary files` line
/// gives the two names, each perhaps quoted: none when the change deletes the file. A name can
/// hold the separator, so the split that gives the same name on both sides wins, as it does
/// for every change but a rename; otherwise the last split whose sides look like names.
fn new_name(names: &[u8], separator: &[u8]) -> Option<Vec<u8>> {
    let side = |raw: &[u8], prefix: &[u8]| -> Option<Vec<u8>> {
        let name = unquote(raw)?;
        if name == b"/dev/null" {
            return Some(name);
        }
        name.strip_prefix(prefix).map(<[u8]>::to_vec)
    };
    let mut found = None;
    for at in 0..names.len() {
        let (old, rest) = names.split_at(at);
        let Some(new) = rest.strip_prefix(separator) else {
            continue;
        };
        let (Some(old), Some(new)) = (side(old, b"a/"), side(new, b"b/")) else {
            continue;
        };
        if old == new || old == b"/dev/null" {
            found = Some(new);
            break;
        }
        found = Some(new);
    }
    found.filter(|name| name != b"/dev/null")
}

fn parse(mut reader: impl BufRead) -> Result<Vec<ChangedFile>, Malformed> {
    let mut files: Vec<ChangedFile> = Vec::new();
    let mut current: Option<ChangedFile> = None;
    // Whether the header of the file being read records a symbolic link or a submodule, and
    // whether it has named the file after the change, which may be /dev/null.
    let mut symlink = false;
    let mut gitlink = false;
    let mut named = false;
    // The file the `diff --git` line names, for a binary file, which has no `+++` line.
    let mut header: Option<Vec<u8>> = None;
    // The lines left in the hunk being read, before and after the change, and the number of the
    // next line after it.
    let (mut old_left, mut new_left, mut next) = (0u64, 0u64, 0u64);
    let mut buffer = Vec::new();
    let mut number = 0u64;
    let finish = |files: &mut Vec<ChangedFile>, current: Option<ChangedFile>, gitlink: bool| {
        if let Some(mut file) =
            current.filter(|file| !file.added.is_empty() || file.left_out.is_some())
        {
            if gitlink {
                file.left_out = Some(SUBMODULE);
                file.added.clear();
            }
            files.push(file);
        }
    };
    loop {
        buffer.clear();
        if reader
            .read_until(b'\n', &mut buffer)
            .map_err(Malformed::Io)?
            == 0
        {
            break;
        }
        number += 1;
        let line = buffer.strip_suffix(b"\n").unwrap_or(&buffer);
        if old_left > 0 || new_left > 0 {
            match line.first() {
                Some(b'+') => {
                    if let Some(file) = current.as_mut() {
                        file.add(next);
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
            finish(&mut files, current.take(), gitlink);
            symlink = false;
            gitlink = false;
            named = false;
            header = line
                .strip_prefix(b"diff --git ")
                .and_then(|names| new_name(names, b" "));
        } else if line.starts_with(b"Binary files ") || line == b"GIT binary patch" {
            // `Binary files a/x and b/x differ`, or with --binary a patch: the file after the
            // change, unless the diff deletes it.
            let name = match line
                .strip_prefix(b"Binary files ")
                .and_then(|rest| rest.strip_suffix(b" differ"))
            {
                Some(names) => new_name(names, b" and "),
                None => header.clone(),
            };
            if let Some(name) = name {
                let path = os_path(name)
                    .ok_or_else(|| Malformed::At(number, "a file name is not UTF-8".into()))?;
                current = Some(ChangedFile {
                    path,
                    added: Vec::new(),
                    left_out: Some(BINARY),
                });
            }
        } else if mode_line && line.ends_with(b" 160000") {
            gitlink = true;
        } else if line.ends_with(b" 120000")
            && (line.starts_with(b"index ")
                || line.starts_with(b"new file mode ")
                || line.starts_with(b"new mode "))
        {
            symlink = true;
            if let Some(file) = current.as_mut() {
                file.left_out = Some(SYMLINK);
            }
        } else if let Some(raw) = line.strip_prefix(b"+++ ") {
            finish(&mut files, current.take(), gitlink);
            named = true;
            // A tab may follow the name, as diff -u writes a date there.
            let raw = raw.split(|&b| b == b'\t').next().unwrap_or(raw);
            if raw == b"/dev/null" {
                continue;
            }
            let name = unquote(raw)
                .ok_or_else(|| Malformed::At(number, "a quoted file name is malformed".into()))?;
            let name = name
                .strip_prefix(b"b/")
                .map_or(name.clone(), <[u8]>::to_vec);
            let path = os_path(name)
                .ok_or_else(|| Malformed::At(number, "a file name is not UTF-8".into()))?;
            current = Some(ChangedFile {
                path,
                added: Vec::new(),
                left_out: symlink.then_some(SYMLINK),
            });
        } else if line.starts_with(b"@@ ") {
            let Some((removed, added, start)) = hunk_header(line) else {
                return Err(Malformed::At(
                    number,
                    "a hunk header is malformed".to_owned(),
                ));
            };
            if !named {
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
    finish(&mut files, current, gitlink);
    Ok(files)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]

    use super::*;

    fn lines(diff: &str) -> Vec<(String, Vec<Range<u64>>, bool)> {
        parse(diff.as_bytes())
            .ok()
            .unwrap()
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
                ("l".to_owned(), vec![1..2], true),
                ("t\u{00E9} x".to_owned(), vec![1..2], false),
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
    fn a_binary_file_is_named_with_why_it_is_not_checked() {
        let diff = "diff --git a/nul_bidi.c b/nul_bidi.c\nnew file mode 100644\n\
                    index 0000000..1234567\nBinary files /dev/null and b/nul_bidi.c differ\n\
                    diff --git a/x and y.png b/x and y.png\nindex 1..2 100644\n\
                    Binary files a/x and y.png and b/x and y.png differ\n\
                    diff --git a/gone.png b/gone.png\ndeleted file mode 100644\n\
                    Binary files a/gone.png and /dev/null differ\n\
                    diff --git \"a/t\\303\\251.bin\" \"b/t\\303\\251.bin\"\nindex 1..2 100644\n\
                    GIT binary patch\nliteral 3\nKcmZ>Y%KQZY\n\nliteral 3\nKcmZ>Y%KQZY\n\n\
                    diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-x\n+y\n";
        let files = parse(diff.as_bytes()).ok().unwrap();
        let named: Vec<(String, Option<&str>)> = files
            .iter()
            .map(|file| (file.path.to_string_lossy().into_owned(), file.left_out))
            .collect();
        assert_eq!(
            named,
            [
                ("nul_bidi.c".to_owned(), Some(BINARY)),
                ("x and y.png".to_owned(), Some(BINARY)),
                ("t\u{00E9}.bin".to_owned(), Some(BINARY)),
                ("a.rs".to_owned(), None),
            ]
        );
    }

    #[test]
    fn a_line_touches_a_range_when_an_added_line_falls_in_it() {
        let file = ChangedFile {
            path: OsString::new(),
            added: vec![4..6, 11..12],
            left_out: None,
        };
        assert!(!file.touches(1, 3));
        assert!(file.touches(3, 4));
        assert!(file.touches(5, 5));
        assert!(!file.touches(6, 10));
        assert!(file.touches(6, 11));
        assert!(!file.touches(12, 99));
        assert!(file.adds_from(11));
        assert!(!file.adds_from(12));
    }

    #[test]
    fn a_cut_or_combined_diff_is_refused() {
        assert!(parse(&b"+++ b/a\n@@ -1 +1,2 @@\n+x\n"[..]).is_err());
        assert!(parse(&b"diff --cc a\n"[..]).is_err());
        assert!(parse(&b"@@ -1 +1 @@\n+x\n"[..]).is_err());
    }
}
