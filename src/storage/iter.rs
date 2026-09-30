//! Range selection and lazy traversal over the live entries in storage.
//!
//! One merge cursor handles shared, mutable, and owning traversal. Because
//! range selection computes index windows up front, stepping through the cursor
//! never needs to search for a deletion marker.

use std::borrow::Borrow;
use std::fmt;
use std::iter::FusedIterator;
use std::ops::{Bound, Range, RangeBounds};
use std::{slice, vec};

use super::{DifferentialSortedArray, End, lower_bound, upper_bound};

/// Traverses live pairs through shared references.
pub(crate) type Iter<'a, K, V> = MergeIter<slice::Iter<'a, (K, V)>, slice::Iter<'a, usize>>;
/// Traverses live pairs mutably; the map adapter exposes only value mutability.
pub(crate) type IterMut<'a, K, V> = MergeIter<slice::IterMut<'a, (K, V)>, slice::Iter<'a, usize>>;
/// Moves out live pairs and drops marked entries as they are skipped or when the iterator is dropped.
pub(crate) type IntoIter<K, V> = MergeIter<vec::IntoIter<(K, V)>, vec::IntoIter<usize>>;

/// Half-open slice ranges into each buffer.
///
/// The selected markers still refer to absolute indices in `main` rather than
/// offsets within its selected slice.
struct Windows {
    main: Range<usize>,
    insertions: Range<usize>,
    marks: Range<usize>,
}

impl<K, V> DifferentialSortedArray<K, V> {
    fn full_windows(&self) -> Windows {
        Windows {
            main: 0..self.main.len(),
            insertions: 0..self.insertions.len(),
            marks: 0..self.deletions.len(),
        }
    }

    /// Validates bounds even on empty storage, then selects a window in each buffer.
    ///
    /// The deletion window contains only markers that fall within the main window.
    fn range_windows<Q: Ord + ?Sized>(&self, bounds: impl RangeBounds<Q>) -> Windows
    where
        K: Borrow<Q>,
    {
        use Bound::{Excluded, Included};

        let (start, end) = (bounds.start_bound(), bounds.end_bound());
        if let (Included(lo) | Excluded(lo), Included(hi) | Excluded(hi)) = (start, end) {
            let order = lo.cmp(hi);
            assert!(!order.is_gt(), "range start is greater than range end");
            assert!(
                !(order.is_eq() && matches!((start, end), (Excluded(_), Excluded(_)))),
                "range start and end are equal and excluded",
            );
        }

        let main = key_window(&self.main, start, end);
        let insertions = key_window(&self.insertions, start, end);
        let marks = self.deletions.partition_point(|&index| index < main.start)
            ..self.deletions.partition_point(|&index| index < main.end);
        Windows {
            main,
            insertions,
            marks,
        }
    }

    fn iter_window(&self, windows: Windows) -> Iter<'_, K, V> {
        MergeIter::new(
            self.main[windows.main.clone()].iter(),
            self.insertions[windows.insertions].iter(),
            self.deletions[windows.marks].iter(),
            windows.main,
        )
    }

    fn iter_window_mut(&mut self, windows: Windows) -> IterMut<'_, K, V> {
        MergeIter::new(
            self.main[windows.main.clone()].iter_mut(),
            self.insertions[windows.insertions].iter_mut(),
            self.deletions[windows.marks].iter(),
            windows.main,
        )
    }

    /// Starts shared traversal of all live pairs in constant time, without compacting.
    pub(crate) fn iter(&self) -> Iter<'_, K, V> {
        self.iter_window(self.full_windows())
    }

    /// Starts mutable traversal using disjoint borrows of the main and insertion buffers.
    pub(crate) fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        let windows = self.full_windows();
        self.iter_window_mut(windows)
    }

    /// Finds the bounds by binary search and shares only the selected slices.
    ///
    /// This method panics if the start bound exceeds the end bound, or if both
    /// bounds are equal and excluded.
    pub(crate) fn range<Q: Ord + ?Sized>(&self, bounds: impl RangeBounds<Q>) -> Iter<'_, K, V>
    where
        K: Borrow<Q>,
    {
        self.iter_window(self.range_windows(bounds))
    }

    /// Computes and validates the same windows as [`Self::range`] before taking
    /// mutable borrows of the selected entry slices.
    pub(crate) fn range_mut<Q: Ord + ?Sized>(
        &mut self,
        bounds: impl RangeBounds<Q>,
    ) -> IterMut<'_, K, V>
    where
        K: Borrow<Q>,
    {
        let windows = self.range_windows(bounds);
        self.iter_window_mut(windows)
    }

    /// Hands the buffers to an owning cursor without allocating or compacting.
    pub(crate) fn into_iter(self) -> IntoIter<K, V> {
        let main = 0..self.main.len();
        MergeIter::new(
            self.main.into_iter(),
            self.insertions.into_iter(),
            self.deletions.into_iter(),
            main,
        )
    }
}

/// Translates validated key bounds into a half-open interval in one sorted buffer.
fn key_window<K: Borrow<Q>, V, Q: Ord + ?Sized>(
    pairs: &[(K, V)],
    start: Bound<&Q>,
    end: Bound<&Q>,
) -> Range<usize> {
    let lo = match start {
        Bound::Included(key) => lower_bound(pairs, key),
        Bound::Excluded(key) => upper_bound(pairs, key),
        Bound::Unbounded => 0,
    };
    let hi = match end {
        Bound::Included(key) => upper_bound(pairs, key),
        Bound::Excluded(key) => lower_bound(pairs, key),
        Bound::Unbounded => pairs.len(),
    };
    lo..hi
}

/// An iterator over an entry or deletion buffer that supports peeking at either end.
///
/// The shared peek borrows the iterator briefly, even when its items are mutable
/// references or owned values.
pub(crate) trait BufferIter: DoubleEndedIterator + ExactSizeIterator {
    type Element;
    /// Views the physical elements that have not been consumed from either end.
    fn remaining(&self) -> &[Self::Element];
}

impl<T> BufferIter for slice::Iter<'_, T> {
    type Element = T;
    fn remaining(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> BufferIter for slice::IterMut<'_, T> {
    type Element = T;
    fn remaining(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> BufferIter for vec::IntoIter<T> {
    type Element = T;
    fn remaining(&self) -> &[T] {
        self.as_slice()
    }
}

/// An exact-size, double-ended cursor over the main and insertion buffers.
///
/// Both ends update `main_window` to track absolute positions in the unread
/// portion of `main`, while `marks` holds exactly the deletion markers within
/// that window. Because every remaining marker falls inside `main_window`, the
/// live count equals the unread entries across both buffers minus the remaining
/// markers.
pub(crate) struct MergeIter<R, D> {
    main: R,
    insertions: R,
    marks: D,
    main_window: Range<usize>,
}

impl<R, D> MergeIter<R, D> {
    fn new(main: R, insertions: R, marks: D, main_window: Range<usize>) -> Self {
        Self {
            main,
            insertions,
            marks,
            main_window,
        }
    }

    /// Borrows the unread windows without moving entries or advancing the cursor.
    pub(crate) fn as_shared<K, V>(&self) -> Iter<'_, K, V>
    where
        R: BufferIter<Element = (K, V)>,
        D: BufferIter<Element = usize>,
    {
        MergeIter::new(
            self.main.remaining().iter(),
            self.insertions.remaining().iter(),
            self.marks.remaining().iter(),
            self.main_window.clone(),
        )
    }

    /// Consumes one physical main entry and moves the corresponding boundary.
    ///
    /// The caller must advance any deletion marker for that position separately.
    fn take_main(&mut self, end: End) -> Option<R::Item>
    where
        R: DoubleEndedIterator,
    {
        let entry = end.take(&mut self.main)?;
        match end {
            End::Front => self.main_window.start += 1,
            End::Back => self.main_window.end -= 1,
        }
        Some(entry)
    }

    /// Skips marked main entries at the requested end, then compares the next
    /// candidates through shared peeks before advancing the chosen buffer's iterator.
    fn step<K: Ord, V>(&mut self, end: End) -> Option<R::Item>
    where
        R: BufferIter<Element = (K, V)>,
        D: BufferIter<Element = usize>,
    {
        if self.main.len() == self.marks.len() && self.insertions.len() == 0 {
            return None;
        }

        while let Some(&mark) = end.peek(self.marks.remaining()) {
            // A remaining marker always refers to an entry in `main_window`.
            let index = match end {
                End::Front => self.main_window.start,
                End::Back => self.main_window.end - 1,
            };
            if mark != index {
                break;
            }
            end.take(&mut self.marks);
            // Advance both cursors before a skipped owned entry can panic on drop.
            drop(self.take_main(end));
        }

        if end.prefers_main(
            end.peek(self.main.remaining()),
            end.peek(self.insertions.remaining()),
        ) {
            self.take_main(end)
        } else {
            end.take(&mut self.insertions)
        }
    }
}

impl<K: Ord, V, R: BufferIter<Element = (K, V)>, D: BufferIter<Element = usize>> Iterator
    for MergeIter<R, D>
{
    type Item = R::Item;

    fn next(&mut self) -> Option<Self::Item> {
        self.step(End::Front)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }

    fn count(self) -> usize {
        self.len()
    }

    fn last(mut self) -> Option<Self::Item> {
        self.next_back()
    }
}

impl<K: Ord, V, R: BufferIter<Element = (K, V)>, D: BufferIter<Element = usize>> DoubleEndedIterator
    for MergeIter<R, D>
{
    fn next_back(&mut self) -> Option<Self::Item> {
        self.step(End::Back)
    }
}

impl<K: Ord, V, R: BufferIter<Element = (K, V)>, D: BufferIter<Element = usize>> ExactSizeIterator
    for MergeIter<R, D>
{
    fn len(&self) -> usize {
        (self.main.len() - self.marks.len())
            .checked_add(self.insertions.len())
            .expect("iterator length overflow")
    }
}

impl<K: Ord, V, R: BufferIter<Element = (K, V)>, D: BufferIter<Element = usize>> FusedIterator
    for MergeIter<R, D>
{
}

/// Forwards the cursor's iterator contracts to a public adapter, optionally
/// projecting each yielded pair into its public item type.
macro_rules! delegate_iterator {
    ([$($generics:tt)*] $name:ty => $item:ty $(, $project:expr)?) => {
        impl<$($generics)*> Iterator for $name {
            type Item = $item;

            fn next(&mut self) -> Option<Self::Item> {
                $crate::storage::iter::delegate_iterator!(@project self.inner.next() $(, $project)?)
            }

            fn size_hint(&self) -> (usize, Option<usize>) {
                self.inner.size_hint()
            }

            fn count(self) -> usize {
                self.inner.count()
            }

            fn last(self) -> Option<Self::Item> {
                $crate::storage::iter::delegate_iterator!(@project self.inner.last() $(, $project)?)
            }
        }

        impl<$($generics)*> DoubleEndedIterator for $name {
            fn next_back(&mut self) -> Option<Self::Item> {
                $crate::storage::iter::delegate_iterator!(@project self.inner.next_back() $(, $project)?)
            }
        }

        impl<$($generics)*> ExactSizeIterator for $name {
            fn len(&self) -> usize {
                self.inner.len()
            }
        }

        impl<$($generics)*> std::iter::FusedIterator for $name {}
    };
    (@project $source:expr, $project:expr) => { $source.map($project) };
    (@project $source:expr) => { $source };
}

/// Clones cursor fields without adding `Clone` bounds on the elements they borrow.
macro_rules! clone_iterator {
    ([$($generics:tt)*] $name:ty, $($field:ident),+ $(,)?) => {
        impl<$($generics)*> Clone for $name {
            fn clone(&self) -> Self {
                Self { $($field: self.$field.clone()),+ }
            }
        }
    };
}

clone_iterator!([K, V] Iter<'_, K, V>, main, insertions, marks, main_window);

pub(crate) fn fmt_remaining<I: Iterator>(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    items: impl Fn() -> I,
) -> fmt::Result
where
    I::Item: fmt::Debug,
{
    struct Remaining<F>(F);

    impl<I: Iterator, F: Fn() -> I> fmt::Debug for Remaining<F>
    where
        I::Item: fmt::Debug,
    {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_list().entries((self.0)()).finish()
        }
    }

    f.debug_tuple(name).field(&Remaining(items)).finish()
}

/// Formats only the remaining logical items, using a clone or a shared cursor.
macro_rules! debug_iterator {
    ([$($generics:tt)*] $name:ident<$($args:tt),+>) => {
        $crate::storage::iter::debug_iterator!([$($generics)*] $name<$($args),+>, |iter| iter.clone());
    };
    ([$($generics:tt)*] $name:ident<$($args:tt),+>, |$this:ident| $items:expr) => {
        impl<$($generics)*> std::fmt::Debug for $name<$($args),+> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let $this = self;
                $crate::storage::iter::fmt_remaining(f, stringify!($name), || $items)
            }
        }
    };
}

pub(crate) use {clone_iterator, debug_iterator, delegate_iterator};
