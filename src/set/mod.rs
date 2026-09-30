//! An ordered set backed by a differential sorted array.

use std::borrow::Borrow;
use std::mem;
use std::ops::RangeBounds;

use crate::storage::DifferentialSortedArray;

mod algebra;
mod iter;
mod traits;

pub use algebra::{Difference, Intersection, SymmetricDifference, Union};
pub use iter::{IntoIter, Iter, Range};

/// An ordered set with buffered insertions and deletions.
///
/// Values that compare equal belong to the same entry. As with `BTreeSet`,
/// changing a stored value in a way that alters its sort order is a logic error.
///
/// Ordering compares sorted live values lexicographically rather than by subset
/// or size.
pub struct DSASet<T> {
    data: DifferentialSortedArray<T, ()>,
}

impl<T> DSASet<T> {
    /// Creates an empty set.
    pub const fn new() -> Self {
        Self {
            data: DifferentialSortedArray::new(),
        }
    }

    /// Returns the number of live entries.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Returns whether the set has no live entries.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Removes and drops all values, including deferred deletions.
    pub fn clear(&mut self) {
        self.data.clear();
    }

    /// Returns the stored value equal to `value`, if present.
    pub fn get<Q: Ord + ?Sized>(&self, value: &Q) -> Option<&T>
    where
        T: Borrow<Q>,
    {
        self.data.get_pair(value).map(|(stored, ())| stored)
    }

    /// Returns whether the set contains an equal value.
    pub fn contains<Q: Ord + ?Sized>(&self, value: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        self.get(value).is_some()
    }
}

impl<T: Ord> DSASet<T> {
    /// Inserts a value and returns whether it was newly added.
    ///
    /// If an equal value is already present, the set retains the stored value.
    pub fn insert(&mut self, value: T) -> bool {
        self.data.insert_with((value, ()), |_, _| ()).is_none()
    }

    /// Inserts a value, replacing and returning an equal stored value if one is present.
    pub fn replace(&mut self, value: T) -> Option<T> {
        self.data.insert_with((value, ()), |stored, (value, ())| {
            mem::replace(&mut stored.0, value)
        })
    }

    /// Removes an equal value and returns whether it was present.
    ///
    /// The removed value may not be dropped until compaction.
    pub fn remove<Q: Ord + ?Sized>(&mut self, value: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        self.remove_with(value, |_| ()).is_some()
    }

    /// Calls `f` on an equal stored value, removes it, and returns the callback's result.
    ///
    /// If `f` panics, the value remains in the set.
    pub fn remove_with<Q: Ord + ?Sized, R>(
        &mut self,
        value: &Q,
        f: impl FnOnce(&T) -> R,
    ) -> Option<R>
    where
        T: Borrow<Q>,
    {
        self.data.remove_with(value, |stored, ()| f(stored))
    }

    /// Removes the least value, or returns `false` if the set is empty.
    ///
    /// The removed value may not be dropped until compaction.
    pub fn remove_first(&mut self) -> bool {
        self.remove_first_with(|_| ()).is_some()
    }

    /// Calls `f` on the least value, removes it, and returns the callback's result.
    ///
    /// When the set is empty, this method returns `None` without calling `f`. If `f` panics,
    /// the value remains in the set.
    pub fn remove_first_with<R>(&mut self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.data.remove_first_with(|stored, ()| f(stored))
    }

    /// Removes the greatest value, or returns `false` if the set is empty.
    ///
    /// The removed value may not be dropped until compaction.
    pub fn remove_last(&mut self) -> bool {
        self.remove_last_with(|_| ()).is_some()
    }

    /// Calls `f` on the greatest value, removes it, and returns the callback's result.
    ///
    /// When the set is empty, this method returns `None` without calling `f`. If `f` panics,
    /// the value remains in the set.
    pub fn remove_last_with<R>(&mut self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.data.remove_last_with(|stored, ()| f(stored))
    }

    /// Merges pending insertions, drops removed values, and requests smaller buffers.
    pub fn compact(&mut self) {
        self.data.compact();
    }

    /// Returns the least value in the set, if any.
    pub fn first(&self) -> Option<&T> {
        self.data.first_pair().map(|(value, ())| value)
    }

    /// Returns the greatest value in the set, if any.
    pub fn last(&self) -> Option<&T> {
        self.data.last_pair().map(|(value, ())| value)
    }

    /// Visits values in order.
    pub fn iter(&self) -> Iter<'_, T> {
        Iter {
            inner: self.data.iter(),
        }
    }

    /// Visits values in the given range in order, using the borrowed value ordering.
    ///
    /// # Panics
    ///
    /// Panics if the start bound is greater than the end bound, or if both bounds are equal and excluded.
    pub fn range<Q: Ord + ?Sized, R: RangeBounds<Q>>(&self, range: R) -> Range<'_, T>
    where
        T: Borrow<Q>,
    {
        Range {
            inner: Iter {
                inner: self.data.range(range),
            },
        }
    }

    /// Retains values for which `f` returns `true`, visiting them in order.
    pub fn retain(&mut self, mut f: impl FnMut(&T) -> bool) {
        self.data.retain(|value, ()| f(value));
    }

    /// Returns all values greater than or equal to `value`, leaving smaller values in `self`.
    pub fn split_off<Q: Ord + ?Sized>(&mut self, value: &Q) -> Self
    where
        T: Borrow<Q>,
    {
        Self {
            data: self.data.split_off(value),
        }
    }
}
