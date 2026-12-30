//! An in-place sort far smaller than the standard library's, for sorts whose equal elements are
//! indistinguishable.
//!
//! Each `sort_unstable` call site instantiates the standard library's pattern-defeating quicksort,
//! about 4 KB of WebAssembly per element type and key. This sort instantiates to a few hundred
//! bytes. It is unstable, so callers use it only where every correct sort gives the same order:
//! the key is the whole element or equal keys mean equal elements. Where equal keys can hold
//! different elements, the standard library's sorts stay, because their order of ties is part of
//! today's output.

/// Sort `v` so that no element is `less` than the one before it, without allocating: insertion
/// sort up to 20 elements, as the standard library does, and beyond that one pass when `v` is
/// already sorted and heapsort otherwise, so the worst case stays O(n log n).
pub fn sort_unstable_by<T>(v: &mut [T], mut less: impl FnMut(&T, &T) -> bool) {
    let len = v.len();
    if len <= 20 {
        for i in 1..len {
            let mut j = i;
            while j > 0 && is_less(v, j, j - 1, &mut less) {
                v.swap(j, j - 1);
                j -= 1;
            }
        }
        return;
    }
    // Input that is already in order, as callers often pass, costs one pass, as in the standard
    // library.
    if (1..len).all(|i| !is_less(v, i, i - 1, &mut less)) {
        return;
    }
    for node in (0..len / 2).rev() {
        sift_down(v, node, len, &mut less);
    }
    for end in (1..len).rev() {
        v.swap(0, end);
        sift_down(v, 0, end, &mut less);
    }
}

/// [`sort_unstable_by`] in the elements' own order.
pub fn sort_unstable<T: Ord>(v: &mut [T]) {
    sort_unstable_by(v, |a, b| a < b);
}

/// [`sort_unstable_by`] ordered by `key`.
pub fn sort_unstable_by_key<T, K: Ord>(v: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_unstable_by(v, |a, b| key(a) < key(b));
}

fn is_less<T>(v: &[T], a: usize, b: usize, less: &mut impl FnMut(&T, &T) -> bool) -> bool {
    match (v.get(a), v.get(b)) {
        (Some(a), Some(b)) => less(a, b),
        _ => false,
    }
}

/// Restore the max-heap order of `v[..end]` below `node`.
fn sift_down<T>(v: &mut [T], mut node: usize, end: usize, less: &mut impl FnMut(&T, &T) -> bool) {
    loop {
        let mut child = 2 * node + 1;
        if child >= end {
            return;
        }
        if child + 1 < end && is_less(v, child, child + 1, less) {
            child += 1;
        }
        if !is_less(v, node, child, less) {
            return;
        }
        v.swap(node, child);
        node = child;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_like_the_standard_library_at_every_length() {
        // A fixed pseudo-random sequence with many repeats, at lengths either side of 20.
        let mut state = 0x2545_F491_u32;
        for len in 0..200 {
            let values: Vec<u32> = (0..len)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state % 37
                })
                .collect();
            let mut expected = values.clone();
            expected.sort_unstable();
            let mut sorted = values.clone();
            sort_unstable(&mut sorted);
            assert_eq!(sorted, expected, "length {len}");
            let mut by_key = values;
            sort_unstable_by_key(&mut by_key, |&v| std::cmp::Reverse(v));
            expected.reverse();
            assert_eq!(by_key, expected, "length {len}, reversed");
        }
    }
}
