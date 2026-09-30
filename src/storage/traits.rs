//! Logical collection traits shared by the map and set wrappers.
//!
//! Trait behavior depends on the sorted live pairs, not their physical locations,
//! allocation sizes, or the presence of marked entries.

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};

use super::DifferentialSortedArray;

impl<K: Ord + Clone, V: Clone> Clone for DifferentialSortedArray<K, V> {
    /// Clones live pairs into a dense main buffer without cloning marked entries.
    fn clone(&self) -> Self {
        Self::from_sorted_unique(self.iter().cloned().collect())
    }
}

impl<K: Ord, V: PartialEq> PartialEq for DifferentialSortedArray<K, V> {
    /// Checks logical lengths first, then compares the live pairs in key order.
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<K: Ord, V: Eq> Eq for DifferentialSortedArray<K, V> {}

impl<K: Ord, V: PartialOrd> PartialOrd for DifferentialSortedArray<K, V> {
    /// Compares the live pair sequences lexicographically, propagating `None`
    /// if an incomparable value is reached before the order is decided.
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.iter().partial_cmp(other.iter())
    }
}

impl<K: Ord, V: Ord> Ord for DifferentialSortedArray<K, V> {
    /// Compares the live pair sequences lexicographically, key before value.
    fn cmp(&self, other: &Self) -> Ordering {
        self.iter().cmp(other.iter())
    }
}

impl<K: Ord + Hash, V: Hash> Hash for DifferentialSortedArray<K, V> {
    /// Hashes the logical length and live pairs in key order.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        for entry in self.iter() {
            entry.hash(state);
        }
    }
}
