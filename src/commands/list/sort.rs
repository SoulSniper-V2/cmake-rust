//! Sorting shared by `list(SORT)` and `$<LIST:SORT>`, as in `cmList::sort`.

use std::cmp::Ordering;
use std::ffi::c_char;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompareMethod {
    String,
    FileBasename,
    Natural,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaseSensitivity {
    Sensitive,
    Insensitive,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OrderMode {
    Ascending,
    Descending,
}

pub(crate) struct SortConfig {
    pub(crate) compare: CompareMethod,
    pub(crate) case: CaseSensitivity,
    pub(crate) order: OrderMode,
}

impl SortConfig {
    pub(crate) fn sort(&self, values: &mut [String]) {
        let ordering = |ord: Ordering| match self.order {
            OrderMode::Ascending => ord,
            OrderMode::Descending => ord.reverse(),
        };
        if self.compare == CompareMethod::String && self.case == CaseSensitivity::Sensitive {
            // With no filters, two equivalent keys are identical values.
            values.sort_unstable_by(|a, b| {
                ordering(crate::bytes::encode(a).cmp(&crate::bytes::encode(b)))
            });
            return;
        }

        let mut entries: Vec<_> = values
            .iter_mut()
            .map(|value| {
                let encoded = crate::bytes::encode(value);
                let bytes = if self.compare == CompareMethod::FileBasename {
                    encoded
                        .rsplit(|&b| b == b'/' || (cfg!(windows) && b == b'\\'))
                        .next()
                        .unwrap_or_default()
                } else {
                    &encoded
                };
                let mut key = bytes.to_vec();
                if self.case == CaseSensitivity::Insensitive {
                    key.make_ascii_lowercase();
                }
                (std::mem::take(value), key)
            })
            .collect();
        let less = |(_, a): &(String, Vec<u8>), (_, b): &(String, Vec<u8>)| {
            let ord = if self.compare == CompareMethod::Natural {
                strverscmp(a, b)
            } else {
                a.cmp(b)
            };
            ordering(ord).is_lt()
        };
        if cfg!(windows) {
            msvc_sort(&mut entries, less);
        } else {
            libstdcxx_sort(&mut entries, less);
        }
        for (slot, (value, _)) in values.iter_mut().zip(entries) {
            *slot = value;
        }
    }
}

/// `cmSystemTools::strverscmp`, which compares NUL-terminated byte strings.
fn strverscmp(left: &[u8], right: &[u8]) -> Ordering {
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while at(left, i) == at(right, i) && at(left, i) != 0 {
        i += 1;
    }
    let a = at(left, i);
    let b = at(right, i);
    if a != b {
        let begin = i - left[..i]
            .iter()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if begin != i || (a.is_ascii_digit() && b.is_ascii_digit()) {
            let zeros = |s: &[u8]| {
                s[begin..]
                    .windows(2)
                    .take_while(|pair| pair[0] == b'0' && pair[1].is_ascii_digit())
                    .count()
            };
            let left_zeros = zeros(left);
            let right_zeros = zeros(right);
            if left_zeros != right_zeros {
                return right_zeros.cmp(&left_zeros);
            }
            if left_zeros == 0 {
                let digits = |s: &[u8]| s[i..].iter().take_while(|c| c.is_ascii_digit()).count();
                let digit_order = digits(left).cmp(&digits(right));
                if digit_order != Ordering::Equal {
                    return digit_order;
                }
            }
        }
    }
    (a as c_char).cmp(&(b as c_char))
}

const MSVC_INSERTION_MAX: usize = 32;

/// MSVC STL `std::sort`. Kitware's Windows oracle is built with this STL,
/// whose treatment of equivalent keys differs observably from libstdc++.
fn msvc_sort<T: Default>(values: &mut [T], less: impl Fn(&T, &T) -> bool) {
    msvc_sort_range(values, values.len() as isize, &less);
}

fn msvc_sort_range<T: Default>(values: &mut [T], mut ideal: isize, less: &impl Fn(&T, &T) -> bool) {
    let mut range = values;
    loop {
        if range.len() <= MSVC_INSERTION_MAX {
            msvc_insertion_sort(range, less);
            return;
        }
        if ideal <= 0 {
            msvc_make_heap(range, less);
            msvc_sort_heap(range, less);
            return;
        }
        let (pfirst, plast) = msvc_partition_by_median_guess(range, less);
        ideal = (ideal >> 1) + (ideal >> 2);
        if pfirst < range.len() - plast {
            let (left, right) = range.split_at_mut(plast);
            msvc_sort_range(&mut left[..pfirst], ideal, less);
            range = right;
        } else {
            let (left, right) = range.split_at_mut(plast);
            msvc_sort_range(right, ideal, less);
            range = &mut left[..pfirst];
        }
    }
}

fn msvc_insertion_sort<T>(values: &mut [T], less: &impl Fn(&T, &T) -> bool)
where
    T: Default,
{
    for mid in 1..values.len() {
        let val = std::mem::take(&mut values[mid]);
        if less(&val, &values[0]) {
            for index in (0..mid).rev() {
                values[index + 1] = std::mem::take(&mut values[index]);
            }
            values[0] = val;
        } else {
            let mut hole = mid;
            loop {
                let prev = hole - 1;
                if !less(&val, &values[prev]) {
                    break;
                }
                values[hole] = std::mem::take(&mut values[prev]);
                hole = prev;
            }
            values[hole] = val;
        }
    }
}

fn msvc_med3<T>(
    values: &mut [T],
    first: usize,
    mid: usize,
    last: usize,
    less: &impl Fn(&T, &T) -> bool,
) {
    if less(&values[mid], &values[first]) {
        values.swap(mid, first);
    }
    if less(&values[last], &values[mid]) {
        values.swap(last, mid);
        if less(&values[mid], &values[first]) {
            values.swap(mid, first);
        }
    }
}

fn msvc_guess_median<T>(
    values: &mut [T],
    first: usize,
    mid: usize,
    last: usize,
    less: &impl Fn(&T, &T) -> bool,
) {
    let count = last - first;
    if count > 40 {
        let step = (count + 1) >> 3;
        let two_step = step << 1;
        msvc_med3(values, first, first + step, first + two_step, less);
        msvc_med3(values, mid - step, mid, mid + step, less);
        msvc_med3(values, last - two_step, last - step, last, less);
        msvc_med3(values, first + step, mid, last - step, less);
    } else {
        msvc_med3(values, first, mid, last, less);
    }
}

fn msvc_partition_by_median_guess<T>(
    values: &mut [T],
    less: &impl Fn(&T, &T) -> bool,
) -> (usize, usize) {
    let mid = values.len() / 2;
    msvc_guess_median(values, 0, mid, values.len() - 1, less);
    msvc_partition_by_pivot(values, mid, less)
}

fn msvc_partition_by_pivot<T>(
    values: &mut [T],
    mut pfirst: usize,
    less: &impl Fn(&T, &T) -> bool,
) -> (usize, usize) {
    let last = values.len();
    let mut plast = pfirst + 1;
    while 0 < pfirst
        && !less(&values[pfirst - 1], &values[pfirst])
        && !less(&values[pfirst], &values[pfirst - 1])
    {
        pfirst -= 1;
    }
    while plast < last
        && !less(&values[plast], &values[pfirst])
        && !less(&values[pfirst], &values[plast])
    {
        plast += 1;
    }

    let mut gfirst = plast;
    let mut glast = pfirst;
    loop {
        while gfirst < last {
            if less(&values[pfirst], &values[gfirst]) {
                gfirst += 1;
                continue;
            }
            if less(&values[gfirst], &values[pfirst]) {
                break;
            }
            if plast != gfirst {
                values.swap(plast, gfirst);
            }
            plast += 1;
            gfirst += 1;
        }

        while 0 < glast {
            let glast_prev = glast - 1;
            if less(&values[glast_prev], &values[pfirst]) {
                glast -= 1;
                continue;
            }
            if less(&values[pfirst], &values[glast_prev]) {
                break;
            }
            pfirst -= 1;
            if pfirst != glast_prev {
                values.swap(pfirst, glast_prev);
            }
            glast -= 1;
        }

        if glast == 0 && gfirst == last {
            return (pfirst, plast);
        }
        if glast == 0 {
            if plast != gfirst {
                values.swap(pfirst, plast);
            }
            plast += 1;
            values.swap(pfirst, gfirst);
            pfirst += 1;
            gfirst += 1;
        } else if gfirst == last {
            glast -= 1;
            pfirst -= 1;
            if glast != pfirst {
                values.swap(glast, pfirst);
            }
            plast -= 1;
            values.swap(pfirst, plast);
        } else {
            glast -= 1;
            values.swap(gfirst, glast);
            gfirst += 1;
        }
    }
}

fn msvc_push_heap_by_index<T>(
    values: &mut [T],
    mut hole: usize,
    top: usize,
    val: T,
    less: &impl Fn(&T, &T) -> bool,
) where
    T: Default,
{
    while top < hole {
        let parent = (hole - 1) >> 1;
        if !less(&values[parent], &val) {
            break;
        }
        values[hole] = std::mem::take(&mut values[parent]);
        hole = parent;
    }
    values[hole] = val;
}

fn msvc_pop_heap_hole_by_index<T>(
    values: &mut [T],
    mut hole: usize,
    bottom: usize,
    val: T,
    less: &impl Fn(&T, &T) -> bool,
) where
    T: Default,
{
    let top = hole;
    let mut index = hole;
    let max_sequence_non_leaf = (bottom - 1) >> 1;
    while index < max_sequence_non_leaf {
        index = 2 * index + 2;
        if less(&values[index], &values[index - 1]) {
            index -= 1;
        }
        values[hole] = std::mem::take(&mut values[index]);
        hole = index;
    }
    if index == max_sequence_non_leaf && bottom.is_multiple_of(2) {
        values[hole] = std::mem::take(&mut values[bottom - 1]);
        hole = bottom - 1;
    }
    msvc_push_heap_by_index(values, hole, top, val, less);
}

fn msvc_pop_heap<T>(values: &mut [T], less: &impl Fn(&T, &T) -> bool)
where
    T: Default,
{
    if values.len() < 2 {
        return;
    }
    let last = values.len() - 1;
    let val = std::mem::take(&mut values[last]);
    values[last] = std::mem::take(&mut values[0]);
    msvc_pop_heap_hole_by_index(values, 0, last, val, less);
}

fn msvc_make_heap<T>(values: &mut [T], less: &impl Fn(&T, &T) -> bool)
where
    T: Default,
{
    let bottom = values.len();
    for hole in (1..=bottom / 2).rev() {
        let hole = hole - 1;
        let val = std::mem::take(&mut values[hole]);
        msvc_pop_heap_hole_by_index(values, hole, bottom, val, less);
    }
}

fn msvc_sort_heap<T>(values: &mut [T], less: &impl Fn(&T, &T) -> bool)
where
    T: Default,
{
    for end in (2..=values.len()).rev() {
        msvc_pop_heap(&mut values[..end], less);
    }
}

const INSERTION_THRESHOLD: usize = 16;

/// The pinned CMake uses libstdc++'s `std::sort`. Equivalent keys can have
/// different original values, so its pivot choices and heap tie breaks
/// determine the observable order.
fn libstdcxx_sort<T>(values: &mut [T], less: impl Fn(&T, &T) -> bool) {
    if values.is_empty() {
        return;
    }
    introsort(values, 2 * values.len().ilog2(), &less);
    // libstdc++ insertion-sorts the first 16 elements, then uses an
    // unguarded insertion sort. Both only move strictly lesser values.
    for i in 1..values.len() {
        let mut pos = i;
        while pos > 0 && less(&values[pos], &values[pos - 1]) {
            values.swap(pos, pos - 1);
            pos -= 1;
        }
    }
}

fn introsort<T>(mut values: &mut [T], mut depth: u32, less: &impl Fn(&T, &T) -> bool) {
    while values.len() > INSERTION_THRESHOLD {
        if depth == 0 {
            heap_sort(values, less);
            return;
        }
        depth -= 1;
        let cut = partition(values, less);
        let (left, right) = values.split_at_mut(cut);
        introsort(right, depth, less);
        values = left;
    }
}

fn partition<T>(values: &mut [T], less: &impl Fn(&T, &T) -> bool) -> usize {
    let a = 1;
    let b = values.len() / 2;
    let c = values.len() - 1;
    let lesser = |i: usize, j: usize| less(&values[i], &values[j]);
    let median = if lesser(a, b) {
        if lesser(b, c) {
            b
        } else if lesser(a, c) {
            c
        } else {
            a
        }
    } else if lesser(a, c) {
        a
    } else if lesser(b, c) {
        c
    } else {
        b
    };
    values.swap(0, median);

    let mut left = 1;
    let mut right = values.len();
    loop {
        while less(&values[left], &values[0]) {
            left += 1;
        }
        right -= 1;
        while less(&values[0], &values[right]) {
            right -= 1;
        }
        if left >= right {
            return left;
        }
        values.swap(left, right);
        left += 1;
    }
}

fn heap_sort<T>(values: &mut [T], less: &impl Fn(&T, &T) -> bool) {
    for parent in (0..values.len() / 2).rev() {
        adjust_heap(values, parent, less);
    }
    for end in (1..values.len()).rev() {
        values.swap(0, end);
        adjust_heap(&mut values[..end], 0, less);
    }
}

fn adjust_heap<T>(values: &mut [T], top: usize, less: &impl Fn(&T, &T) -> bool) {
    // Move the old root down to a leaf before pushing it back up. Swapping
    // keeps the value at the hole and preserves libstdc++'s moves when
    // children compare equal and the right child is promoted.
    let mut hole = top;
    while hole < values.len() / 2 {
        let left = 2 * hole + 1;
        let right = left + 1;
        let child = if right < values.len() && !less(&values[right], &values[left]) {
            right
        } else {
            left
        };
        values.swap(hole, child);
        hole = child;
    }
    while hole > top {
        let parent = (hole - 1) / 2;
        if !less(&values[parent], &values[hole]) {
            break;
        }
        values.swap(parent, hole);
        hole = parent;
    }
}

#[cfg(test)]
mod tests {
    use sha2::Digest as _;

    use super::*;

    fn basename_key(value: &str) -> Vec<u8> {
        value
            .rsplit('/')
            .next()
            .unwrap()
            .as_bytes()
            .to_ascii_lowercase()
    }

    #[test]
    fn msvc_sort_matches_windows_oracle_quicksort_partitioning() {
        let mut mixed: Vec<(String, Vec<u8>)> = (0..=63usize)
            .map(|i| {
                let key = (13 * i + 1) % 5;
                let suffix = match key {
                    0 => "A".to_owned(),
                    1 => "a".to_owned(),
                    _ => key.to_string(),
                };
                let value = format!("dir{i}/{suffix}");
                let key = basename_key(&value);
                (value, key)
            })
            .collect();
        // FILE_BASENAME CASE INSENSITIVE ORDER DESCENDING.
        msvc_sort(&mut mixed, |(_, a), (_, b)| a.cmp(b).is_gt());
        let joined = mixed
            .iter()
            .map(|(value, _)| value.as_str())
            .collect::<Vec<_>>()
            .join(";");
        assert_eq!(
            joined,
            "dir0/a;dir50/a;dir53/A;dir3/A;dir28/A;dir5/a;dir58/A;dir30/a;dir8/A;dir60/a;dir10/a;dir63/A;dir33/A;dir13/A;dir35/a;dir15/a;dir38/A;dir43/A;dir18/A;dir45/a;dir20/a;dir55/a;dir48/A;dir23/A;dir40/a;dir25/a;dir1/4;dir31/4;dir6/4;dir26/4;dir11/4;dir16/4;dir21/4;dir46/4;dir51/4;dir41/4;dir56/4;dir36/4;dir61/4;dir4/3;dir9/3;dir44/3;dir14/3;dir29/3;dir19/3;dir34/3;dir39/3;dir49/3;dir54/3;dir24/3;dir59/3;dir22/2;dir52/2;dir27/2;dir37/2;dir2/2;dir7/2;dir57/2;dir42/2;dir12/2;dir17/2;dir32/2;dir62/2;dir47/2"
        );
    }

    #[test]
    fn msvc_sort_matches_windows_oracle_for_equal_keys() {
        let mut organ_pipe: Vec<(String, Vec<u8>)> = (0..=500usize)
            .map(|i| {
                let offset = if i < 250 { i } else { 500 - i };
                let value = format!("dir{i}/{}", 1000 + offset / 2);
                let key = basename_key(&value);
                (value, key)
            })
            .collect();
        msvc_sort(&mut organ_pipe, |(_, a), (_, b)| a.cmp(b).is_lt());
        let joined = organ_pipe
            .iter()
            .map(|(value, _)| value.as_str())
            .collect::<Vec<_>>()
            .join(";");
        assert_eq!(
            sha2::Sha256::digest(joined.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            "1ad3bdcd0c88520a99ac8dc7fcce6ce712195e7608359c113f2a375e43e89b95"
        );
    }
}
