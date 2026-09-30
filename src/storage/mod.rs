//! Shared storage for [`DSAMap`](crate::DSAMap) and [`DSASet`](crate::DSASet).
//!
//! Point updates stage insertions and deletions instead of shifting entries in
//! the main buffer. Compaction eventually applies those staged changes, but
//! reads and collection traits observe them immediately without compacting
//! first.

use std::borrow::Borrow;
use std::mem;

mod compact;
pub(crate) mod entry;
mod extend;
pub(crate) mod iter;
#[cfg(test)]
mod tests;
mod traits;

/// A floor for the compaction threshold so small collections can still batch updates.
const MIN_BUF_SIZE: usize = 8;

/// A sorted main buffer paired with staging buffers that hold insertions and
/// deletions until compaction.
///
/// All three buffers are kept in sorted order: `main` and `insertions` by key,
/// and `deletions` by main-buffer index. Live keys in `main` and `insertions`
/// are disjoint, although deleting and reinserting a key can leave it in both
/// buffers at once, with its old `main` slot marked in `deletions`.
pub(crate) struct DifferentialSortedArray<K, V> {
    /// The main buffer, including entries awaiting destruction.
    main: Vec<(K, V)>,
    /// Newly inserted live entries not yet in the main buffer.
    insertions: Vec<(K, V)>,
    /// Absolute positions in `main` that reads and traversal must skip.
    deletions: Vec<usize>,
}

/// A key's live location or the sorted insertion position for an absent key.
///
/// Repeat the lookup after compaction or an edit that invalidates a position.
enum SearchResult {
    Found(LiveLocation),
    /// The key is absent and belongs at this index in the insertion buffer.
    InsertAt(usize),
}

impl SearchResult {
    fn live_location(self) -> Option<LiveLocation> {
        match self {
            Self::Found(location) => Some(location),
            Self::InsertAt(_) => None,
        }
    }
}

struct MainEntryPositions {
    main_index: usize,
    /// The slot where this entry's deletion marker would go.
    deletion_slot: usize,
}

/// The position of a live entry, before any mutation or compaction.
enum LiveLocation {
    Main(MainEntryPositions),
    Insertion(usize),
}

#[derive(Clone, Copy)]
enum End {
    Front,
    Back,
}

impl End {
    fn peek<T>(self, buffer: &[T]) -> Option<&T> {
        match self {
            Self::Front => buffer.first(),
            Self::Back => buffer.last(),
        }
    }

    fn prefers_main<K: Ord, V>(self, main: Option<&(K, V)>, insertion: Option<&(K, V)>) -> bool {
        match (main, insertion) {
            (Some((main, _)), Some((insertion, _))) => match self {
                Self::Front => main.cmp(insertion).is_lt(),
                Self::Back => main.cmp(insertion).is_gt(),
            },
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    fn take<I: DoubleEndedIterator>(self, iter: &mut I) -> Option<I::Item> {
        match self {
            Self::Front => iter.next(),
            Self::Back => iter.next_back(),
        }
    }
}

impl<K, V> DifferentialSortedArray<K, V> {
    /// Creates empty storage without allocating any buffers.
    pub(crate) const fn new() -> Self {
        Self {
            main: Vec::new(),
            insertions: Vec::new(),
            deletions: Vec::new(),
        }
    }

    /// Wraps a buffer of strictly increasing keys with empty staging buffers
    /// and releases its spare capacity.
    ///
    /// The caller must uphold the ordering invariant because this method does
    /// not validate the buffer.
    fn from_sorted_unique(mut main: Vec<(K, V)>) -> Self {
        main.shrink_to_fit();
        Self {
            main,
            ..Self::new()
        }
    }

    /// Counts live entries in the main and insertion buffers, excluding marked entries.
    pub(crate) fn len(&self) -> usize {
        (self.main.len() - self.deletions.len())
            .checked_add(self.insertions.len())
            .expect("collection length overflow")
    }

    /// Returns whether no live entries remain, even if marked entries are retained.
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Detaches all buffers before dropping their entries, including marked ones.
    ///
    /// Because the buffers are swapped out first, the collection remains empty
    /// if an element destructor panics.
    pub(crate) fn clear(&mut self) {
        // Swap out the buffers before dropping them so a panicking destructor
        // cannot leave partially cleared storage behind.
        drop(mem::replace(self, Self::new()));
    }

    /// Checks whether either staging buffer is at or above the limit for the
    /// physical main length, including after a merge panic.
    fn staging_at_limit(&self) -> bool {
        staging_len_at_limit(
            self.insertions.len().max(self.deletions.len()),
            self.main.len(),
        )
    }

    /// Searches for a live key using its borrowed ordering.
    ///
    /// A marked hit in `main` still requires searching `insertions`, because
    /// the same key may have been reinserted with a new representative.
    fn lookup<Q: Ord + ?Sized>(&self, key: &Q) -> SearchResult
    where
        K: Borrow<Q>,
    {
        if let Some(positions) = self.find_live_main(key) {
            return SearchResult::Found(LiveLocation::Main(positions));
        }

        match self
            .insertions
            .binary_search_by(|(k, _)| k.borrow().cmp(key))
        {
            Ok(index) => SearchResult::Found(LiveLocation::Insertion(index)),
            Err(index) => SearchResult::InsertAt(index),
        }
    }

    /// Returns a live main index and the position where its deletion marker would go.
    fn find_live_main<Q: Ord + ?Sized>(&self, key: &Q) -> Option<MainEntryPositions>
    where
        K: Borrow<Q>,
    {
        let main_index = self
            .main
            .binary_search_by(|(k, _)| k.borrow().cmp(key))
            .ok()?;
        let deletion_slot = self.deletions.binary_search(&main_index).err()?;
        Some(MainEntryPositions {
            main_index,
            deletion_slot,
        })
    }

    /// Returns the stored key representative and value for a live match.
    pub(crate) fn get_pair<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&(K, V)>
    where
        K: Borrow<Q>,
    {
        Some(self.pair_at(self.lookup(key).live_location()?))
    }

    fn pair_at(&self, location: LiveLocation) -> &(K, V) {
        match location {
            LiveLocation::Main(positions) => &self.main[positions.main_index],
            LiveLocation::Insertion(index) => &self.insertions[index],
        }
    }

    fn pair_at_mut(&mut self, location: LiveLocation) -> &mut (K, V) {
        match location {
            LiveLocation::Main(positions) => &mut self.main[positions.main_index],
            LiveLocation::Insertion(index) => &mut self.insertions[index],
        }
    }

    /// Borrows the matching live value mutably without exposing the key to mutation.
    pub(crate) fn get_value_mut<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        let location = self.lookup(key).live_location()?;
        Some(&mut self.pair_at_mut(location).1)
    }
}

impl<K: Ord, V> DifferentialSortedArray<K, V> {
    /// Sorts and deduplicates `entries` in place, then releases any spare capacity.
    ///
    /// For equal keys, this keeps the first key and the last value. If the input
    /// has no duplicates or spare capacity, the storage reuses its allocation
    /// directly.
    pub(crate) fn from_unsorted(mut entries: Vec<(K, V)>) -> Self {
        sort_dedup(&mut entries);
        Self::from_sorted_unique(entries)
    }

    /// Retries a failed compaction if staging is full.
    ///
    /// Because a successful merge empties the insertion buffer, the absent key's
    /// insertion index becomes zero.
    fn prepare_staged_insert(&mut self, index: usize) -> usize {
        if self.staging_at_limit() {
            self.merge_pending();
            debug_assert!(self.insertions.is_empty());
            0
        } else {
            index
        }
    }

    /// Stages an absent key at its insertion index and reports whether to compact now.
    fn stage_insert(&mut self, index: usize, pair: (K, V)) -> bool {
        self.insertions.insert(index, pair);
        staging_len_at_limit(self.insertions.len(), self.main.len())
    }

    /// Updates a live entry with `on_occupied` and returns its result, or stages
    /// a new pair and returns `None`.
    ///
    /// The callback must leave the stored key equal under `Ord`. Only a new
    /// insertion can trigger compaction, since an in-place update does not grow
    /// the staging buffer.
    pub(crate) fn insert_with<R>(
        &mut self,
        pair: (K, V),
        on_occupied: impl FnOnce(&mut (K, V), (K, V)) -> R,
    ) -> Option<R> {
        match self.lookup(&pair.0) {
            SearchResult::Found(location) => Some(on_occupied(self.pair_at_mut(location), pair)),
            SearchResult::InsertAt(index) => {
                let index = self.prepare_staged_insert(index);
                if self.stage_insert(index, pair) {
                    self.merge_pending();
                }
                None
            }
        }
    }

    /// Calls `f` on a live match before removing it, returning `None` on a miss.
    ///
    /// If `f` panics, the entry stays live. Removing a staged entry drops the
    /// pair immediately, whereas removing a main-buffer entry marks it for
    /// destruction during compaction.
    pub(crate) fn remove_with<Q: Ord + ?Sized, R>(
        &mut self,
        key: &Q,
        f: impl FnOnce(&K, &V) -> R,
    ) -> Option<R>
    where
        K: Borrow<Q>,
    {
        self.remove_located_with(|data| data.lookup(key).live_location(), f)
    }

    pub(crate) fn first_pair(&self) -> Option<&(K, V)> {
        Some(self.pair_at(self.endpoint(End::Front)?))
    }

    pub(crate) fn last_pair(&self) -> Option<&(K, V)> {
        Some(self.pair_at(self.endpoint(End::Back)?))
    }

    pub(crate) fn remove_first_with<R>(&mut self, f: impl FnOnce(&K, &V) -> R) -> Option<R> {
        self.remove_located_with(|data| data.endpoint(End::Front), f)
    }

    pub(crate) fn remove_last_with<R>(&mut self, f: impl FnOnce(&K, &V) -> R) -> Option<R> {
        self.remove_located_with(|data| data.endpoint(End::Back), f)
    }

    fn endpoint(&self, end: End) -> Option<LiveLocation> {
        let main = self.main_endpoint(end);
        let main_pair = main
            .as_ref()
            .map(|positions| &self.main[positions.main_index]);
        let insertion = end.peek(&self.insertions);
        if end.prefers_main(main_pair, insertion) {
            main.map(LiveLocation::Main)
        } else {
            insertion.map(|_| {
                LiveLocation::Insertion(match end {
                    End::Front => 0,
                    End::Back => self.insertions.len() - 1,
                })
            })
        }
    }

    /// Returns the nearest live main index and where its deletion marker would go.
    fn main_endpoint(&self, end: End) -> Option<MainEntryPositions> {
        let main_len = self.main.len();
        let marks_len = self.deletions.len();
        if main_len == marks_len {
            return None;
        }

        // The sorted, unique markers match the indices from this end up to the
        // first gap. After a gap, every remaining marker is farther in than its offset.
        let is_edge_mark = |offset| match end {
            End::Front => self.deletions[offset] == offset,
            End::Back => self.deletions[marks_len - 1 - offset] == main_len - 1 - offset,
        };
        let skipped = if marks_len <= MIN_BUF_SIZE {
            (0..marks_len)
                .take_while(|&offset| is_edge_mark(offset))
                .count()
        } else if !is_edge_mark(0) {
            0
        } else {
            let (mut lo, mut hi) = (1, marks_len);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if is_edge_mark(mid) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        Some(match end {
            End::Front => MainEntryPositions {
                main_index: skipped,
                deletion_slot: skipped,
            },
            End::Back => MainEntryPositions {
                main_index: main_len - 1 - skipped,
                deletion_slot: marks_len - skipped,
            },
        })
    }

    /// Removes the selected live entry, reselecting it if a compaction retry moves it.
    fn remove_located_with<R>(
        &mut self,
        locate: impl Fn(&Self) -> Option<LiveLocation>,
        f: impl FnOnce(&K, &V) -> R,
    ) -> Option<R> {
        let mut location = locate(self)?;
        if matches!(location, LiveLocation::Main(_)) && self.staging_at_limit() {
            self.merge_pending();
            location = locate(self)?;
        }

        match location {
            LiveLocation::Main(MainEntryPositions {
                main_index,
                deletion_slot,
            }) => {
                let (stored_key, value) = &self.main[main_index];
                let result = f(stored_key, value);
                self.deletions.insert(deletion_slot, main_index);
                if staging_len_at_limit(self.deletions.len(), self.main.len()) {
                    self.merge_pending();
                }
                Some(result)
            }
            LiveLocation::Insertion(index) => {
                let (stored_key, value) = &self.insertions[index];
                let result = f(stored_key, value);
                drop(self.insertions.remove(index));
                Some(result)
            }
        }
    }

    /// Merges pending updates, filters live pairs in ascending key order, and
    /// trims excess capacity.
    ///
    /// The predicate may modify each value before deciding whether to keep it.
    pub(crate) fn retain(&mut self, mut f: impl FnMut(&K, &mut V) -> bool) {
        // A panic in `f` or a removed entry's destructor unwinds out of
        // `Vec::retain_mut` and skips any trailing cleanup. This guard trims
        // `main` and both empty staging buffers on normal return and unwind
        // alike.
        struct TrimOnDrop<'a, K, V>(&'a mut DifferentialSortedArray<K, V>);

        impl<K, V> Drop for TrimOnDrop<'_, K, V> {
            fn drop(&mut self) {
                self.0.main.shrink_to_fit();
                compact::trim_staging_capacity(&mut self.0.insertions, self.0.main.len());
                compact::trim_staging_capacity(&mut self.0.deletions, self.0.main.len());
            }
        }

        self.merge_pending();
        let guard = TrimOnDrop(self);
        guard.0.main.retain_mut(|(key, value)| f(key, value));
    }

    /// Merges pending updates, splits at the first key at or above `key`, and
    /// trims excess capacity.
    ///
    /// Both the retained and returned collections have empty staging buffers.
    pub(crate) fn split_off<Q: Ord + ?Sized>(&mut self, key: &Q) -> Self
    where
        K: Borrow<Q>,
    {
        self.merge_pending();
        let at = lower_bound(&self.main, key);
        let right = Self::from_sorted_unique(self.main.split_off(at));
        self.main.shrink_to_fit();
        compact::trim_staging_capacity(&mut self.insertions, self.main.len());
        compact::trim_staging_capacity(&mut self.deletions, self.main.len());
        right
    }
}

/// Stably sorts by key, keeping the first key and last value in each equal group.
fn sort_dedup<K: Ord, V>(entries: &mut Vec<(K, V)>) {
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries.dedup_by(|later, retained| {
        if later.0.cmp(&retained.0).is_eq() {
            // `dedup_by` drops `later`, so swap values to keep the later value
            // with the earlier key.
            mem::swap(&mut later.1, &mut retained.1);
            true
        } else {
            false
        }
    });
}

/// Tests `staging_len >= max(MIN_BUF_SIZE, floor_sqrt(main_len))` without taking a root.
///
/// Once the minimum is met, the test is equivalent to `main_len < (staging_len + 1)^2`.
/// If the addition or multiplication overflows, the square exceeds any `main_len`.
#[inline]
fn staging_len_at_limit(staging_len: usize, main_len: usize) -> bool {
    staging_len >= MIN_BUF_SIZE
        && staging_len
            .checked_add(1)
            .and_then(|next| next.checked_mul(next))
            .is_none_or(|square| main_len < square)
}

/// Finds the first position in the sorted buffer whose key is at least `key`,
/// or returns `pairs.len()` if all keys are smaller.
fn lower_bound<K: Borrow<Q>, V, Q: Ord + ?Sized>(pairs: &[(K, V)], key: &Q) -> usize {
    pairs.partition_point(|(k, _)| k.borrow().cmp(key).is_lt())
}

/// Finds the first position in the sorted buffer whose key is strictly greater
/// than `key`, or returns `pairs.len()` if no such key exists.
fn upper_bound<K: Borrow<Q>, V, Q: Ord + ?Sized>(pairs: &[(K, V)], key: &Q) -> usize {
    pairs.partition_point(|(k, _)| k.borrow().cmp(key).is_le())
}
