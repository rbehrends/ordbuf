use std::fmt::Debug;

use crate::storage::iter::{self, clone_iterator, debug_iterator, delegate_iterator};

/// A shared iterator over the set's values in order.
pub struct Iter<'a, T> {
    pub(super) inner: iter::Iter<'a, T, ()>,
}

delegate_iterator!(['a, T: Ord] Iter<'a, T> => &'a T, |(value, ())| value);
clone_iterator!([T] Iter<'_, T>, inner);
debug_iterator!([T: Ord + Debug] Iter<'_, T>);

/// A shared iterator over a range of values in order.
pub struct Range<'a, T> {
    pub(super) inner: Iter<'a, T>,
}

delegate_iterator!(['a, T: Ord] Range<'a, T> => &'a T);
clone_iterator!([T] Range<'_, T>, inner);
debug_iterator!([T: Ord + Debug] Range<'_, T>);

/// An owning iterator over the set's values in order.
pub struct IntoIter<T> {
    pub(super) inner: iter::IntoIter<T, ()>,
}

delegate_iterator!([T: Ord] IntoIter<T> => T, |(value, ())| value);
debug_iterator!([T: Ord + Debug] IntoIter<T>, |iter| Iter { inner: iter.inner.as_shared() });
