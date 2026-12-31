//! .NET Framework 4.0's `List.Sort` (an assembly targeting v4.0 gets the legacy depth-limited quicksort: median of three, heapsort past
//! depth 32). It is not stable, so stable's order among equal elements comes from this exact algorithm.

/// Which helper the sort goes through: `List.Sort()` on `IComparable` elements, or `List.Sort(Comparison)` / an `IComparer`.
/// They differ only in the heapsort fallback.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Comparable,
    Comparer,
}

/// Sorts `v` like .NET 4.0's `List.Sort`.
pub fn sort<T>(v: &mut [T], cmp: impl Fn(&T, &T) -> std::cmp::Ordering, kind: Kind) {
    if v.len() > 1 {
        let r = v.len() as isize - 1;
        quicksort(v, 0, r, &cmp, 32, kind)
    }
}

fn quicksort<T>(
    v: &mut [T],
    mut left: isize,
    mut right: isize,
    cmp: &impl Fn(&T, &T) -> std::cmp::Ordering,
    mut depth: i32,
    kind: Kind,
) {
    use std::cmp::Ordering::{Greater, Less};
    let at = |i: isize| i as usize;
    let swap_if_greater = |v: &mut [T], a: isize, b: isize| {
        if a != b && cmp(&v[at(a)], &v[at(b)]) == Greater {
            v.swap(at(a), at(b))
        }
    };
    loop {
        if depth == 0 {
            return heapsort(v, at(left), at(right), cmp, kind);
        }
        let (mut i, mut j) = (left, right);
        let mid = i + ((j - i) >> 1);
        swap_if_greater(v, i, mid);
        swap_if_greater(v, i, j);
        swap_if_greater(v, mid, j);
        // the pivot is an element, not a slot: follow it through the swaps
        let mut x = mid;
        loop {
            while cmp(&v[at(x)], &v[at(i)]) == Greater {
                i += 1
            }
            while cmp(&v[at(x)], &v[at(j)]) == Less {
                j -= 1
            }
            if i > j {
                break;
            }
            if i < j {
                v.swap(at(i), at(j));
                if x == i {
                    x = j
                } else if x == j {
                    x = i
                }
            }
            i += 1;
            j -= 1;
            if i > j {
                break;
            }
        }
        depth -= 1;
        if j - left <= right - i {
            if left < j {
                quicksort(v, left, j, cmp, depth, kind)
            }
            left = i;
        } else {
            if i < right {
                quicksort(v, i, right, cmp, depth, kind)
            }
            right = j;
        }
        if left >= right {
            return;
        }
    }
}

fn heapsort<T>(
    v: &mut [T],
    lo: usize,
    hi: usize,
    cmp: &impl Fn(&T, &T) -> std::cmp::Ordering,
    kind: Kind,
) {
    let n = hi - lo + 1;
    for i in (1..=n / 2).rev() {
        down_heap(v, i, n, lo, cmp, kind)
    }
    for i in (2..=n).rev() {
        v.swap(lo, lo + i - 1);
        down_heap(v, 1, i - 1, lo, cmp, kind);
    }
}

/// The `IComparable` variant stops only when the larger child is smaller than the sinking element (equal ones keep sinking); the
/// comparer variant stops as soon as the element isn't smaller than that child.
fn down_heap<T>(
    v: &mut [T],
    mut i: usize,
    n: usize,
    lo: usize,
    cmp: &impl Fn(&T, &T) -> std::cmp::Ordering,
    kind: Kind,
) {
    use std::cmp::Ordering::Less;
    while i <= n / 2 {
        let mut child = 2 * i;
        if child < n && cmp(&v[lo + child - 1], &v[lo + child]) == Less {
            child += 1
        }
        let stop = match kind {
            Kind::Comparable => cmp(&v[lo + child - 1], &v[lo + i - 1]) == Less,
            Kind::Comparer => cmp(&v[lo + i - 1], &v[lo + child - 1]) != Less,
        };
        if stop {
            break;
        }
        v.swap(lo + i - 1, lo + child - 1);
        i = child;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heapsort_fallback_differs_only_in_the_variants_tie_handling() {
        // past depth 32 the sort falls back to heapsort; equal keys tagged by their start position
        let v: Vec<(i32, usize)> = (0..200).map(|i| ((i * 7919 % 13) as i32, i)).collect();
        let by_key = |a: &(i32, usize), b: &(i32, usize)| a.0.cmp(&b.0);
        let (mut a, mut b) = (v.clone(), v.clone());
        if a.len() > 1 {
            let r = a.len() as isize - 1;
            quicksort(&mut a, 0, r, &by_key, 0, Kind::Comparable)
        }
        if b.len() > 1 {
            let r = b.len() as isize - 1;
            quicksort(&mut b, 0, r, &by_key, 0, Kind::Comparer)
        }
        assert!(a.windows(2).all(|w| w[0].0 <= w[1].0) && b.windows(2).all(|w| w[0].0 <= w[1].0));
        assert_ne!(a, b);
    }
}
