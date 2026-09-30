//! Storage-level entry handles, including vacant insertion across compaction.

use super::{DifferentialSortedArray, SearchResult};

/// A live pair or a cached position for staging a new pair.
pub(crate) enum Entry<'a, K, V> {
    Occupied(&'a mut (K, V)),
    Vacant(VacantEntry<'a, K, V>),
}

/// An absent key and its insertion index, protected by an exclusive storage borrow.
pub(crate) struct VacantEntry<'a, K, V> {
    data: &'a mut DifferentialSortedArray<K, V>,
    key: K,
    index: usize,
}

impl<K: Ord, V> DifferentialSortedArray<K, V> {
    /// Looks up the key without changing storage, even if staging is already full.
    pub(crate) fn entry(&mut self, key: K) -> Entry<'_, K, V> {
        match self.lookup(&key) {
            SearchResult::Found(location) => Entry::Occupied(self.pair_at_mut(location)),
            SearchResult::InsertAt(index) => Entry::Vacant(VacantEntry {
                data: self,
                key,
                index,
            }),
        }
    }
}

impl<K, V> VacantEntry<'_, K, V> {
    pub(crate) fn key(&self) -> &K {
        &self.key
    }

    pub(crate) fn into_key(self) -> K {
        self.key
    }
}

impl<'a, K: Ord, V> VacantEntry<'a, K, V> {
    /// Stages the new pair, tracking its final position if compaction is needed.
    pub(crate) fn insert(self, value: V) -> &'a mut V {
        let Self { data, key, index } = self;
        let index = data.prepare_staged_insert(index);

        if data.stage_insert(index, (key, value)) {
            let index = data
                .merge_pending_tracking(Some(index))
                .expect("tracked insertion must survive compaction");
            &mut data.main[index].1
        } else {
            &mut data.insertions[index].1
        }
    }
}
