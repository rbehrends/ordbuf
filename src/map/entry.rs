//! Borrowed entry handles for updating a map after one lookup.

use std::{fmt, mem};

use crate::storage::entry::{Entry as StorageEntry, VacantEntry as StorageVacantEntry};

use super::DSAMap;

/// An occupied or vacant entry in a [`DSAMap`].
///
/// Because this handle borrows the map exclusively, it can inspect or update
/// the entry without searching again unless an interrupted compaction must be
/// retried.
#[derive(Debug)]
pub enum Entry<'a, K, V> {
    /// A matching live entry.
    Occupied(OccupiedEntry<'a, K, V>),
    /// A key with no live entry.
    Vacant(VacantEntry<'a, K, V>),
}

/// A borrowed view of a live map entry.
pub struct OccupiedEntry<'a, K, V> {
    pair: &'a mut (K, V),
}

/// A borrowed view of a key that is not present in the map.
///
/// Dropping the handle does not insert the key.
pub struct VacantEntry<'a, K, V> {
    inner: StorageVacantEntry<'a, K, V>,
}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for OccupiedEntry<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OccupiedEntry")
            .field("key", self.key())
            .field("value", self.get())
            .finish()
    }
}

impl<K: fmt::Debug, V> fmt::Debug for VacantEntry<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VacantEntry")
            .field("key", self.key())
            .finish()
    }
}

impl<K: Ord, V> DSAMap<K, V> {
    /// Returns the entry for `key`, allowing in-place inspection, insertion, or update.
    ///
    /// When the key is already present, the entry retains the stored key rather
    /// than the supplied one. Changing a key's sort order while an entry handle
    /// is live is a logic error.
    ///
    /// ```
    /// use ordbuf::DSAMap;
    ///
    /// let mut counts = DSAMap::new();
    /// for key in ["red", "blue", "red"] {
    ///     *counts.entry(key).or_insert(0) += 1;
    /// }
    /// assert_eq!(counts.get("red"), Some(&2));
    /// ```
    pub fn entry(&mut self, key: K) -> Entry<'_, K, V> {
        match self.data.entry(key) {
            StorageEntry::Occupied(pair) => Entry::Occupied(OccupiedEntry { pair }),
            StorageEntry::Vacant(inner) => Entry::Vacant(VacantEntry { inner }),
        }
    }
}

impl<K, V> Entry<'_, K, V> {
    /// Returns the stored key on a hit, or the supplied key on a miss.
    pub fn key(&self) -> &K {
        match self {
            Self::Occupied(entry) => entry.key(),
            Self::Vacant(entry) => entry.key(),
        }
    }

    /// Calls `f` on the value if occupied, then returns the entry for chaining.
    pub fn and_modify(mut self, f: impl FnOnce(&mut V)) -> Self {
        if let Self::Occupied(entry) = &mut self {
            f(entry.get_mut());
        }
        self
    }
}

impl<'a, K: Ord, V> Entry<'a, K, V> {
    /// Inserts `default` if vacant, then returns a mutable reference to the value.
    pub fn or_insert(self, default: V) -> &'a mut V {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(default),
        }
    }

    /// Computes and inserts a value only if vacant, then returns a mutable reference to it.
    pub fn or_insert_with(self, default: impl FnOnce() -> V) -> &'a mut V {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(default()),
        }
    }

    /// Computes and inserts a value only if vacant, passing the supplied key to `default`,
    /// then returns a mutable reference to the stored value.
    pub fn or_insert_with_key(self, default: impl FnOnce(&K) -> V) -> &'a mut V {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => {
                let value = default(entry.key());
                entry.insert(value)
            }
        }
    }

    /// Inserts `V::default()` if vacant, then returns a mutable reference to the value.
    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }
}

impl<'a, K, V> OccupiedEntry<'a, K, V> {
    /// Returns the key stored in the map.
    pub fn key(&self) -> &K {
        &self.pair.0
    }

    /// Borrows the stored value.
    pub fn get(&self) -> &V {
        &self.pair.1
    }

    /// Borrows the stored value mutably for the lifetime of this handle's borrow.
    pub fn get_mut(&mut self) -> &mut V {
        &mut self.pair.1
    }

    /// Consumes the handle and borrows the value mutably for the map borrow's lifetime.
    pub fn into_mut(self) -> &'a mut V {
        &mut self.pair.1
    }

    /// Replaces and returns the old value, retaining the stored key.
    pub fn insert(&mut self, value: V) -> V {
        mem::replace(self.get_mut(), value)
    }
}

impl<K, V> VacantEntry<'_, K, V> {
    /// Borrows the key that would be inserted.
    pub fn key(&self) -> &K {
        self.inner.key()
    }

    /// Returns the supplied key without inserting it.
    pub fn into_key(self) -> K {
        self.inner.into_key()
    }
}

impl<'a, K: Ord, V> VacantEntry<'a, K, V> {
    /// Inserts the key and value, returning a mutable reference to the new value.
    ///
    /// Any automatic compaction completes before the value is borrowed.
    pub fn insert(self, value: V) -> &'a mut V {
        self.inner.insert(value)
    }
}
