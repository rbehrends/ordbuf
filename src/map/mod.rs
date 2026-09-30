//! An ordered key-value collection backed by a differential sorted array.

use std::borrow::Borrow;
use std::mem;
use std::ops::RangeBounds;

use crate::storage::DifferentialSortedArray;

mod entry;
mod iter;
mod traits;

pub use entry::{Entry, OccupiedEntry, VacantEntry};
pub use iter::{
    IntoIter, IntoKeys, IntoValues, Iter, IterMut, Keys, Range, RangeMut, Values, ValuesMut,
};

/// An ordered map with buffered insertions and deletions.
///
/// Keys that compare equal identify the same entry. As with `BTreeMap`, changing
/// a stored key in a way that alters its sort order is a logic error.
///
/// Ordering compares live `(key, value)` pairs lexicographically in key order.
pub struct DSAMap<K, V> {
    data: DifferentialSortedArray<K, V>,
}

impl<K, V> DSAMap<K, V> {
    /// Creates an empty map.
    pub const fn new() -> Self {
        Self {
            data: DifferentialSortedArray::new(),
        }
    }

    /// Returns the number of live entries.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Returns whether the map has no live entries.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Removes all entries and drops their keys and values, including deferred deletions.
    pub fn clear(&mut self) {
        self.data.clear();
    }

    /// Returns the value for a key, if present.
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.data.get_pair(key).map(|(_, value)| value)
    }

    /// Returns the stored key and value for a matching key.
    pub fn get_key_value<Q: Ord + ?Sized>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
    {
        self.data.get_pair(key).map(|(key, value)| (key, value))
    }

    /// Returns a mutable reference to the value for a key, if present.
    pub fn get_mut<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        self.data.get_value_mut(key)
    }

    /// Returns whether the map contains the key.
    pub fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.get(key).is_some()
    }
}

impl<K: Ord, V> DSAMap<K, V> {
    /// Inserts a key-value pair, replacing and returning the old value if the key is already present.
    ///
    /// When replacing a value, the map retains the original stored key.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.data.insert_with((key, value), |stored, (_, value)| {
            mem::replace(&mut stored.1, value)
        })
    }

    /// Removes a matching entry and returns whether it was present.
    ///
    /// The removed key and value may not be dropped until compaction.
    pub fn remove<Q: Ord + ?Sized>(&mut self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.remove_with(key, |_, _| ()).is_some()
    }

    /// Calls `f` on a matching entry, removes it, and returns the callback's result.
    ///
    /// If `f` panics, the entry remains in the map.
    pub fn remove_with<Q: Ord + ?Sized, R>(
        &mut self,
        key: &Q,
        f: impl FnOnce(&K, &V) -> R,
    ) -> Option<R>
    where
        K: Borrow<Q>,
    {
        self.data.remove_with(key, f)
    }

    /// Removes the entry with the least key, or returns `false` if the map is empty.
    ///
    /// The removed key and value may not be dropped until compaction.
    pub fn remove_first(&mut self) -> bool {
        self.remove_first_with(|_, _| ()).is_some()
    }

    /// Calls `f` on the entry with the least key, removes it, and returns the callback's result.
    ///
    /// When the map is empty, this method returns `None` without calling `f`. If `f` panics,
    /// the entry remains in the map.
    pub fn remove_first_with<R>(&mut self, f: impl FnOnce(&K, &V) -> R) -> Option<R> {
        self.data.remove_first_with(f)
    }

    /// Removes the entry with the greatest key, or returns `false` if the map is empty.
    ///
    /// The removed key and value may not be dropped until compaction.
    pub fn remove_last(&mut self) -> bool {
        self.remove_last_with(|_, _| ()).is_some()
    }

    /// Calls `f` on the entry with the greatest key, removes it, and returns the callback's result.
    ///
    /// When the map is empty, this method returns `None` without calling `f`. If `f` panics,
    /// the entry remains in the map.
    pub fn remove_last_with<R>(&mut self, f: impl FnOnce(&K, &V) -> R) -> Option<R> {
        self.data.remove_last_with(f)
    }

    /// Merges pending insertions, drops removed entries, and requests smaller buffers.
    pub fn compact(&mut self) {
        self.data.compact();
    }

    /// Returns the first key-value pair in key order, if any.
    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        self.data.first_pair().map(|(key, value)| (key, value))
    }

    /// Returns the last key-value pair in key order, if any.
    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        self.data.last_pair().map(|(key, value)| (key, value))
    }

    /// Visits entries in key order.
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter {
            inner: self.data.iter(),
        }
    }

    /// Visits keys and mutable values in key order.
    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        IterMut {
            inner: self.data.iter_mut(),
        }
    }

    /// Visits keys in order.
    pub fn keys(&self) -> Keys<'_, K, V> {
        Keys { inner: self.iter() }
    }

    /// Visits values in key order.
    pub fn values(&self) -> Values<'_, K, V> {
        Values { inner: self.iter() }
    }

    /// Visits mutable values in key order.
    pub fn values_mut(&mut self) -> ValuesMut<'_, K, V> {
        ValuesMut {
            inner: self.iter_mut(),
        }
    }

    /// Consumes the map and yields its keys in order.
    pub fn into_keys(self) -> IntoKeys<K, V> {
        IntoKeys {
            inner: self.into_iter(),
        }
    }

    /// Consumes the map and yields its values in key order.
    pub fn into_values(self) -> IntoValues<K, V> {
        IntoValues {
            inner: self.into_iter(),
        }
    }

    /// Visits entries in the given range in key order, using the borrowed key ordering.
    ///
    /// # Panics
    ///
    /// Panics if the start bound is greater than the end bound, or if both bounds are equal and excluded.
    pub fn range<Q: Ord + ?Sized, R: RangeBounds<Q>>(&self, range: R) -> Range<'_, K, V>
    where
        K: Borrow<Q>,
    {
        Range {
            inner: Iter {
                inner: self.data.range(range),
            },
        }
    }

    /// Visits keys and mutable values in the given range in key order.
    ///
    /// # Panics
    ///
    /// Panics if the start bound is greater than the end bound, or if both bounds are equal and excluded.
    pub fn range_mut<Q: Ord + ?Sized, R: RangeBounds<Q>>(&mut self, range: R) -> RangeMut<'_, K, V>
    where
        K: Borrow<Q>,
    {
        RangeMut {
            inner: IterMut {
                inner: self.data.range_mut(range),
            },
        }
    }

    /// Retains entries for which `f` returns `true`, visiting them in key order.
    pub fn retain(&mut self, f: impl FnMut(&K, &mut V) -> bool) {
        self.data.retain(f);
    }

    /// Returns all entries with keys greater than or equal to `key`, leaving smaller keys in `self`.
    pub fn split_off<Q: Ord + ?Sized>(&mut self, key: &Q) -> Self
    where
        K: Borrow<Q>,
    {
        Self {
            data: self.data.split_off(key),
        }
    }
}
