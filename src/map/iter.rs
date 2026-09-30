use std::fmt::Debug;

use crate::storage::iter::{self, clone_iterator, debug_iterator, delegate_iterator};

/// A shared iterator over entries in key order.
pub struct Iter<'a, K, V> {
    pub(super) inner: iter::Iter<'a, K, V>,
}

delegate_iterator!(['a, K: Ord, V] Iter<'a, K, V> => (&'a K, &'a V), |(key, value)| (key, value));
clone_iterator!([K, V] Iter<'_, K, V>, inner);
debug_iterator!([K: Ord + Debug, V: Debug] Iter<'_, K, V>);

/// An iterator over keys and mutable values in key order.
pub struct IterMut<'a, K, V> {
    pub(super) inner: iter::IterMut<'a, K, V>,
}

delegate_iterator!(['a, K: Ord, V] IterMut<'a, K, V> => (&'a K, &'a mut V), |(key, value)| (&*key, value));
debug_iterator!([K: Ord + Debug, V: Debug] IterMut<'_, K, V>, |iter| iter.as_shared());

impl<K, V> IterMut<'_, K, V> {
    fn as_shared(&self) -> Iter<'_, K, V> {
        Iter {
            inner: self.inner.as_shared(),
        }
    }
}

/// A shared iterator over a range of entries in key order.
pub struct Range<'a, K, V> {
    pub(super) inner: Iter<'a, K, V>,
}

delegate_iterator!(['a, K: Ord, V] Range<'a, K, V> => (&'a K, &'a V));
clone_iterator!([K, V] Range<'_, K, V>, inner);
debug_iterator!([K: Ord + Debug, V: Debug] Range<'_, K, V>);

/// An iterator over a range of keys and mutable values in key order.
pub struct RangeMut<'a, K, V> {
    pub(super) inner: IterMut<'a, K, V>,
}

delegate_iterator!(['a, K: Ord, V] RangeMut<'a, K, V> => (&'a K, &'a mut V));
debug_iterator!([K: Ord + Debug, V: Debug] RangeMut<'_, K, V>, |iter| iter.inner.as_shared());

/// A shared iterator over the map's keys in order.
pub struct Keys<'a, K, V> {
    pub(super) inner: Iter<'a, K, V>,
}

delegate_iterator!(['a, K: Ord, V] Keys<'a, K, V> => &'a K, |(key, _)| key);
clone_iterator!([K, V] Keys<'_, K, V>, inner);
debug_iterator!([K: Ord + Debug, V] Keys<'_, K, V>);

/// A shared iterator over the map's values in key order.
pub struct Values<'a, K, V> {
    pub(super) inner: Iter<'a, K, V>,
}

delegate_iterator!(['a, K: Ord, V] Values<'a, K, V> => &'a V, |(_, value)| value);
clone_iterator!([K, V] Values<'_, K, V>, inner);
debug_iterator!([K: Ord, V: Debug] Values<'_, K, V>);

/// An iterator over mutable references to the map's values in key order.
pub struct ValuesMut<'a, K, V> {
    pub(super) inner: IterMut<'a, K, V>,
}

delegate_iterator!(['a, K: Ord, V] ValuesMut<'a, K, V> => &'a mut V, |(_, value)| value);
debug_iterator!([K: Ord, V: Debug] ValuesMut<'_, K, V>, |iter| Values { inner: iter.inner.as_shared() });

/// An owning iterator over entries in key order.
pub struct IntoIter<K, V> {
    pub(super) inner: iter::IntoIter<K, V>,
}

delegate_iterator!([K: Ord, V] IntoIter<K, V> => (K, V));
debug_iterator!([K: Ord + Debug, V: Debug] IntoIter<K, V>, |iter| iter.as_shared());

impl<K, V> IntoIter<K, V> {
    fn as_shared(&self) -> Iter<'_, K, V> {
        Iter {
            inner: self.inner.as_shared(),
        }
    }
}

/// An owning iterator over keys in order, dropping their associated values.
pub struct IntoKeys<K, V> {
    pub(super) inner: IntoIter<K, V>,
}

delegate_iterator!([K: Ord, V] IntoKeys<K, V> => K, |(key, _)| key);
debug_iterator!([K: Ord + Debug, V] IntoKeys<K, V>, |iter| Keys { inner: iter.inner.as_shared() });

/// An owning iterator over values in key order, dropping their associated keys.
pub struct IntoValues<K, V> {
    pub(super) inner: IntoIter<K, V>,
}

delegate_iterator!([K: Ord, V] IntoValues<K, V> => V, |(_, value)| value);
debug_iterator!([K: Ord, V: Debug] IntoValues<K, V>, |iter| Values { inner: iter.inner.as_shared() });
