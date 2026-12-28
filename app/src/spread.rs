// SPDX-License-Identifier: MIT
//! Which pages of a comic face each other: pairs, except that a book's cover and wide pages (a drawing across both
//! pages, scanned as one) stand alone.

/// How many pages are shown with page `at` first (1 or 2). `wide` answers for pages already loaded.
pub fn shown(at: usize, count: usize, cover: bool, wide: impl Fn(usize) -> bool) -> usize {
    let alone = (cover && at == 0) || at + 1 >= count || wide(at) || wide(at + 1);
    if alone { 1 } else { 2 }
}

/// How many pages to go back from page `at`.
pub fn back(at: usize, cover: bool, wide: impl Fn(usize) -> bool) -> usize {
    if at < 2 || (cover && at == 2) || wide(at - 1) || wide(at - 2) { at.min(1) } else { 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(count: usize, cover: bool, wide: &[usize]) -> Vec<Vec<usize>> {
        let w = |i: usize| wide.contains(&i);
        let (mut at, mut v) = (0, vec![]);
        while at < count {
            let n = shown(at, count, cover, w);
            v.push((at..at + n).collect());
            at += n;
        }
        v
    }

    #[test]
    fn spreads() {
        assert_eq!(walk(6, true, &[]), [vec![0], vec![1, 2], vec![3, 4], vec![5]]);
        assert_eq!(walk(4, false, &[]), [vec![0, 1], vec![2, 3]]);
        assert_eq!(walk(7, true, &[3]), [vec![0], vec![1, 2], vec![3], vec![4, 5], vec![6]]);
        assert_eq!(walk(5, true, &[2]), [vec![0], vec![1], vec![2], vec![3, 4]]);
        assert_eq!(walk(1, true, &[]), [vec![0]]);
    }

    #[test]
    fn going_back_undoes_going_forward() {
        for wide in [&[][..], &[3], &[5]] {
            let w = |i: usize| wide.contains(&i);
            let s = walk(9, true, wide);
            for p in s.windows(2) {
                assert_eq!(p[1][0] - back(p[1][0], true, w), p[0][0], "{wide:?} {p:?}");
            }
        }
        assert_eq!(back(0, true, |_| false), 0);
    }
}
