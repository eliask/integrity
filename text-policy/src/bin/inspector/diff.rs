//! A bounded difference between two inputs for `compare`: the places where they differ, each an
//! addition, a removal or a replacement, aligned by Unicode scalars when both inputs are UTF-8
//! and by bytes otherwise.

use std::ops::Range;

/// The most edits the alignment looks for. Past it, `compare` gives one coarse difference from
/// the first differing place to the last.
pub(super) const MAX_EDITS: usize = 512;

/// One place where the inputs differ: a byte range of each, either of which may be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Hunk {
    pub(super) before: Range<usize>,
    pub(super) after: Range<usize>,
}

impl Hunk {
    pub(super) fn kind(&self) -> &'static str {
        match (self.before.is_empty(), self.after.is_empty()) {
            (true, _) => "addition",
            (_, true) => "removal",
            _ => "replacement",
        }
    }
}

/// The differences between two inputs.
pub(super) struct Diff {
    pub(super) hunks: Vec<Hunk>,
    /// Whether the inputs were aligned by scalars, both being UTF-8, rather than bytes.
    pub(super) scalars: bool,
    /// Whether the alignment gave up past [`MAX_EDITS`] and `hunks` is one coarse difference.
    pub(super) coarse: bool,
}

/// Each token's start offset, and the end of the last.
fn token_starts(bytes: &[u8], scalars: bool) -> Vec<usize> {
    let mut starts: Vec<usize> = match (scalars, std::str::from_utf8(bytes)) {
        (true, Ok(text)) => text.char_indices().map(|(at, _)| at).collect(),
        _ => (0..bytes.len()).collect(),
    };
    starts.push(bytes.len());
    starts
}

// The diagonals are indexed from 0 to 2 * max + 2 by construction, within `v`.
#[allow(clippy::indexing_slicing)]
pub(super) fn diff(a: &[u8], b: &[u8]) -> Diff {
    let scalars = std::str::from_utf8(a).is_ok() && std::str::from_utf8(b).is_ok();
    let (sa, sb) = (token_starts(a, scalars), token_starts(b, scalars));
    fn token<'b>(starts: &[usize], bytes: &'b [u8], i: usize) -> &'b [u8] {
        match (starts.get(i), starts.get(i + 1)) {
            (Some(&s), Some(&e)) => bytes.get(s..e).unwrap_or_default(),
            _ => &[],
        }
    }
    let (n, m) = (sa.len() - 1, sb.len() - 1);
    let equal = |i: usize, j: usize| token(&sa, a, i) == token(&sb, b, j);
    // Common prefix and suffix, in tokens.
    let mut prefix = 0;
    while prefix < n && prefix < m && equal(prefix, prefix) {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < n - prefix && suffix < m - prefix && equal(n - 1 - suffix, m - 1 - suffix) {
        suffix += 1;
    }
    let (n1, m1) = (n - prefix - suffix, m - prefix - suffix);
    let span = |starts: &[usize], from: usize, to: usize| {
        starts.get(from).copied().unwrap_or(0)..starts.get(to).copied().unwrap_or(0)
    };
    if n1 == 0 && m1 == 0 {
        return Diff {
            hunks: Vec::new(),
            scalars,
            coarse: false,
        };
    }
    let coarse = || Diff {
        hunks: vec![Hunk {
            before: span(&sa, prefix, prefix + n1),
            after: span(&sb, prefix, prefix + m1),
        }],
        scalars,
        coarse: false,
    };
    // Myers' greedy alignment over the middle, keeping each round's furthest reaches. A
    // diagonal k = x - y; `v[off + k]` is the furthest x reached on it.
    let eq = |x: isize, y: isize| {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return false;
        };
        equal(prefix + x, prefix + y)
    };
    let (Ok(n1i), Ok(m1i), Ok(max)) = (
        isize::try_from(n1),
        isize::try_from(m1),
        isize::try_from((n1 + m1).min(MAX_EDITS)),
    ) else {
        let mut result = coarse();
        result.coarse = true;
        return result;
    };
    let off = max + 1;
    let at = |k: isize| usize::try_from(off + k).unwrap_or(0);
    let mut v = vec![0isize; usize::try_from(2 * max + 3).unwrap_or(0)];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'search: for d in 0..=max {
        trace.push(v.clone());
        for k in (-d..=d).step_by(2) {
            let down = k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]);
            let mut x = if down { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n1i && y < m1i && eq(x, y) {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n1i && y >= m1i {
                found = Some(d);
                break 'search;
            }
        }
    }
    let Some(d_end) = found else {
        let mut result = coarse();
        result.coarse = true;
        return result;
    };
    // Walk back through the rounds: each round's edit, from the point before it to the point
    // after it, in token positions of the middle.
    let mut steps: Vec<(isize, isize, isize, isize)> = Vec::new();
    let (mut x, mut y) = (n1i, m1i);
    for d in (1..=d_end).rev() {
        let v = &trace[usize::try_from(d).unwrap_or(0)];
        let k = x - y;
        let down = k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]);
        let prev_k = if down { k + 1 } else { k - 1 };
        let prev_x = v[at(prev_k)];
        let prev_y = prev_x - prev_k;
        let (edit_x, edit_y) = if down {
            (prev_x, prev_y + 1)
        } else {
            (prev_x + 1, prev_y)
        };
        steps.push((prev_x, prev_y, edit_x, edit_y));
        (x, y) = (prev_x, prev_y);
    }
    steps.reverse();
    let pos = |p: isize| prefix + usize::try_from(p).unwrap_or(0);
    let mut hunks: Vec<Hunk> = Vec::new();
    for (px, py, sx, sy) in steps {
        let (before, after) = (span(&sa, pos(px), pos(sx)), span(&sb, pos(py), pos(sy)));
        match hunks.last_mut() {
            Some(last) if last.before.end == before.start && last.after.end == after.start => {
                last.before.end = before.end;
                last.after.end = after.end;
            }
            _ => hunks.push(Hunk { before, after }),
        }
    }
    Diff {
        hunks,
        scalars,
        coarse: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(a: &str, b: &str) -> Vec<(&'static str, Range<usize>, Range<usize>)> {
        diff(a.as_bytes(), b.as_bytes())
            .hunks
            .iter()
            .map(|h| (h.kind(), h.before.clone(), h.after.clone()))
            .collect()
    }

    #[test]
    fn differences_are_aligned_and_classified() {
        assert_eq!(kinds("same", "same"), []);
        assert_eq!(kinds("ab\u{200B}c", "abc"), [("removal", 2..5, 2..2)]);
        assert_eq!(kinds("abc", "aXbc"), [("addition", 1..1, 1..2)]);
        assert_eq!(
            kinds("a\u{00A0}bc d", "a bc-d"),
            [("replacement", 1..3, 1..2), ("replacement", 5..6, 4..5)]
        );
        assert_eq!(
            kinds("x\u{200B}y\r\nz", "xy\nz"),
            [("removal", 1..4, 1..1), ("removal", 5..6, 2..2)]
        );
    }

    #[test]
    fn malformed_input_is_aligned_by_bytes() {
        let d = diff(b"a\xFFb", b"ab");
        assert!(!d.scalars);
        assert_eq!(
            d.hunks,
            [Hunk {
                before: 1..2,
                after: 1..1
            }]
        );
    }

    #[test]
    fn too_many_edits_give_one_coarse_difference() {
        let a: String = (0..2000)
            .map(|i| if i % 2 == 0 { 'a' } else { 'b' })
            .collect();
        let b: String = (0..2000)
            .map(|i| if i % 3 == 0 { 'a' } else { 'c' })
            .collect();
        let d = diff(a.as_bytes(), b.as_bytes());
        assert!(d.coarse);
        assert_eq!(d.hunks.len(), 1);
    }
}
