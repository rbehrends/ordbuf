use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Index;

use super::{DSAMap, IntoIter, Iter, IterMut};
use crate::storage::DifferentialSortedArray;

impl<K: Ord, V> IntoIterator for DSAMap<K, V> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            inner: self.data.into_iter(),
        }
    }
}

impl<'a, K: Ord, V> IntoIterator for &'a DSAMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K: Ord, V> IntoIterator for &'a mut DSAMap<K, V> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<K: Ord, V> Extend<(K, V)> for DSAMap<K, V> {
    /// Extends the map, preserving stored keys and taking the last value for each key.
    ///
    /// A large input of known size may be buffered before any entries are updated.
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        self.data.extend_pairs(iter.into_iter());
    }
}

impl<K: Ord, V> FromIterator<(K, V)> for DSAMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Self::from(iter.into_iter().collect::<Vec<_>>())
    }
}

impl<K: Ord, V> From<Vec<(K, V)>> for DSAMap<K, V> {
    fn from(entries: Vec<(K, V)>) -> Self {
        Self {
            data: DifferentialSortedArray::from_unsorted(entries),
        }
    }
}

impl<K: Ord, V, const N: usize> From<[(K, V); N]> for DSAMap<K, V> {
    fn from(entries: [(K, V); N]) -> Self {
        Self::from(Vec::from(entries))
    }
}

impl<K, V> Default for DSAMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Ord + Clone, V: Clone> Clone for DSAMap<K, V> {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
        }
    }
}

impl<K: Ord + fmt::Debug, V: fmt::Debug> fmt::Debug for DSAMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K: Ord, V: PartialEq> PartialEq for DSAMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl<K: Ord, V: Eq> Eq for DSAMap<K, V> {}

impl<K: Ord, V: PartialOrd> PartialOrd for DSAMap<K, V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.data.partial_cmp(&other.data)
    }
}

impl<K: Ord, V: Ord> Ord for DSAMap<K, V> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.data.cmp(&other.data)
    }
}

impl<K: Ord + Hash, V: Hash> Hash for DSAMap<K, V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.data.hash(state);
    }
}

impl<K: Borrow<Q>, V, Q: Ord + ?Sized> Index<&Q> for DSAMap<K, V> {
    type Output = V;

    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("no entry found for key")
    }
}
