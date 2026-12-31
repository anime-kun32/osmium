//! A list that only grows at its end, shared without copying: a clone is a view of the items there were when it was taken, and adding
//! more through one handle leaves every other view as it was (a live play's results, handed to each drawn frame).
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Buf<T> {
    cells: Box<[UnsafeCell<MaybeUninit<T>>]>,
    /// how many cells have been handed to a writer: each is claimed once, by the handle that ends exactly there
    claimed: AtomicUsize,
}

// SAFETY: a cell is written once, by the one handle that claimed it, before any handle's length covers it; from then on it is only read.
unsafe impl<T: Send + Sync> Sync for Buf<T> {}

pub struct Shared<T> {
    buf: Arc<Buf<T>>,
    len: usize,
}

impl<T: Copy> Shared<T> {
    /// Add `items` at the end: in place when the buffer has room and nothing was added past this handle's end, else in a new buffer
    /// twice the size (so a growing list is copied a logarithmic number of times, not once per addition).
    pub fn extend_from_slice(&mut self, items: &[T]) {
        if items.is_empty() {
            return;
        }
        let end = self.len + items.len();
        if end <= self.buf.cells.len()
            && self
                .buf
                .claimed
                .compare_exchange(self.len, end, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            // SAFETY: the claim made cells len..end this handle's alone, and no view covers them yet
            for (c, &x) in self.buf.cells[self.len..end].iter().zip(items) {
                unsafe {
                    (*c.get()).write(x);
                }
            }
        } else {
            let cells = self
                .iter()
                .chain(items)
                .map(|&x| MaybeUninit::new(x))
                .chain(std::iter::repeat_with(MaybeUninit::uninit))
                .take((end * 2).max(16))
                .map(UnsafeCell::new)
                .collect();
            self.buf = Arc::new(Buf {
                cells,
                claimed: AtomicUsize::new(end),
            });
        }
        self.len = end;
    }

    /// The same items in the same buffer (nothing was added between the two).
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.buf, &other.buf) && self.len == other.len
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = [T];
    // SAFETY: cells ..len were written before this handle's length reached them and are never written again; both wrappers are
    // transparent over T
    fn deref(&self) -> &[T] {
        unsafe { std::slice::from_raw_parts(self.buf.cells.as_ptr() as *const T, self.len) }
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self {
            buf: self.buf.clone(),
            len: self.len,
        }
    }
}
impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self {
            buf: Arc::new(Buf {
                cells: Box::new([]),
                claimed: AtomicUsize::new(0),
            }),
            len: 0,
        }
    }
}
impl<T: std::fmt::Debug> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        (**self).fmt(f)
    }
}
impl<T: Copy> From<Vec<T>> for Shared<T> {
    fn from(v: Vec<T>) -> Self {
        let mut s = Self::default();
        s.extend_from_slice(&v);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_keep_their_items_while_the_list_grows() {
        let mut w = Shared::default();
        let (mut views, mut all): (Vec<Shared<u32>>, Vec<u32>) = (vec![], vec![]);
        for i in 0..200u32 {
            w.extend_from_slice(&[i, i * 3]);
            all.extend([i, i * 3]);
            views.push(w.clone());
        }
        for (k, v) in views.iter().enumerate() {
            assert_eq!(**v, all[..(k + 1) * 2])
        }
        // mostly in place: the buffer changed only when it was full
        assert!(
            views
                .windows(2)
                .filter(|p| !Arc::ptr_eq(&p[0].buf, &p[1].buf))
                .count()
                < 8
        );
        assert!(views[199].same(&w) && !views[198].same(&w));
        // an older view that adds its own items gets its own buffer: the others don't see them
        let mut old = views[10].clone();
        old.extend_from_slice(&[7, 7, 7]);
        assert_eq!(old[22..], [7, 7, 7]);
        assert_eq!(*views[11], all[..24]);
        assert_eq!(*w, all[..]);
    }
}
