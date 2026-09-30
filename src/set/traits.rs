use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

use super::{DSASet, IntoIter, Iter};
use crate::storage::DifferentialSortedArray;

impl<T: Ord> IntoIterator for DSASet<T> {
    type Item = T;
    type IntoIter = IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            inner: self.data.into_iter(),
        }
    }
}

impl<'a, T: Ord> IntoIterator for &'a DSASet<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: Ord> Extend<T> for DSASet<T> {
    /// Extends the set, keeping the stored value or the first equal incoming value.
    ///
    /// A large input of known size may be buffered before any entries are updated.
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        self.data
            .extend_pairs(iter.into_iter().map(|value| (value, ())));
    }
}

impl<T: Ord> FromIterator<T> for DSASet<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self {
            data: DifferentialSortedArray::from_unsorted(
                iter.into_iter().map(|value| (value, ())).collect(),
            ),
        }
    }
}

impl<T: Ord> From<Vec<T>> for DSASet<T> {
    fn from(values: Vec<T>) -> Self {
        values.into_iter().collect()
    }
}

impl<T: Ord, const N: usize> From<[T; N]> for DSASet<T> {
    fn from(values: [T; N]) -> Self {
        values.into_iter().collect()
    }
}

impl<T> Default for DSASet<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Ord + Clone> Clone for DSASet<T> {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
        }
    }
}

impl<T: Ord + fmt::Debug> fmt::Debug for DSASet<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<T: Ord> PartialEq for DSASet<T> {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl<T: Ord> Eq for DSASet<T> {}

impl<T: Ord> PartialOrd for DSASet<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T: Ord> Ord for DSASet<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.data.cmp(&other.data)
    }
}

impl<T: Ord + Hash> Hash for DSASet<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.data.hash(state);
    }
}
