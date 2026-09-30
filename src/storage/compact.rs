//! Compaction for the differential sorted array.
//!
//! Compaction runs all key comparisons during a planning pass before any entries
//! move. It then writes live entries into an exact-sized `main` buffer and trims
//! oversized staging buffers to preserve `O(sqrt(n))` space overhead. Pairs marked
//! for deletion are dropped only after the new state is installed.

use std::mem;

use super::{DifferentialSortedArray, MIN_BUF_SIZE};

/// Output layout computed against the original buffers, before moving any entries.
pub(super) struct MergePlan {
    output_len: usize,
    /// One increasing output index per staged insertion, in staging order.
    insertion_positions: Vec<usize>,
}

impl MergePlan {
    /// Counts live main keys preceding each insertion using a forward scan.
    ///
    /// This is the only merge phase that compares keys, and it skips all marked
    /// entries.
    pub(super) fn build<'a, K: Ord + 'a, V>(
        main: &[(K, V)],
        deletions: &[usize],
        keys: impl Iterator<Item = &'a K>,
        insertion_len: usize,
    ) -> Self {
        let live_main_len = main.len() - deletions.len();
        let output_len = live_main_len
            .checked_add(insertion_len)
            .expect("collection length overflow");
        let mut insertion_positions = Vec::with_capacity(insertion_len);
        let mut markers = deletions.iter().copied().peekable();
        let mut main_index = 0;
        let mut preceding = 0usize;

        for (insertion_index, key) in keys.enumerate() {
            while let Some((main_key, _)) = main.get(main_index) {
                if markers.next_if_eq(&main_index).is_none() {
                    if main_key.cmp(key).is_lt() {
                        preceding += 1;
                    } else {
                        break;
                    }
                }
                main_index += 1;
            }
            insertion_positions.push(
                preceding
                    .checked_add(insertion_index)
                    .expect("merge position overflow"),
            );
        }

        debug_assert_eq!(insertion_positions.len(), insertion_len);
        Self {
            output_len,
            insertion_positions,
        }
    }

    pub(super) fn prepare<K, V>(self, deletion_len: usize) -> PreparedMerge<K, V> {
        let merged = Vec::with_capacity(self.output_len);
        let deleted = Vec::with_capacity(deletion_len);
        PreparedMerge {
            plan: self,
            merged,
            deleted,
        }
    }
}

pub(super) struct PreparedMerge<K, V> {
    plan: MergePlan,
    merged: Vec<(K, V)>,
    deleted: Vec<(K, V)>,
}

impl<K, V> PreparedMerge<K, V> {
    #[must_use]
    pub(super) fn apply(
        mut self,
        main: &mut Vec<(K, V)>,
        mut incoming: impl ExactSizeIterator<Item = (K, V)>,
        deletions: &mut Vec<usize>,
    ) -> Vec<(K, V)> {
        // Neither key comparisons nor element destructors run while installing
        // the new state. The caller drops the returned marked entries only
        // after trimming the staging buffers.
        let mut old_main = mem::take(main).into_iter();
        let mut main_index = 0usize;
        let mut del_pos = 0usize;

        let mut take_live =
            |mut count: usize, merged: &mut Vec<(K, V)>, deleted: &mut Vec<(K, V)>| {
                while count > 0 {
                    if let Some(&next_del) = deletions.get(del_pos) {
                        if main_index == next_del {
                            deleted.push(old_main.next().expect("marked main entry"));
                            main_index += 1;
                            del_pos += 1;
                            continue;
                        }
                        let run = count.min(next_del - main_index);
                        merged.extend(old_main.by_ref().take(run));
                        main_index += run;
                        count -= run;
                    } else {
                        merged.extend(old_main.by_ref().take(count));
                        main_index += count;
                        break;
                    }
                }
            };

        for &pos in &self.plan.insertion_positions {
            let run = pos - self.merged.len();
            take_live(run, &mut self.merged, &mut self.deleted);
            self.merged
                .push(incoming.next().expect("planned insertion"));
        }

        let remaining_live = self.plan.output_len - self.merged.len();
        take_live(remaining_live, &mut self.merged, &mut self.deleted);
        self.deleted.extend(old_main);

        debug_assert_eq!(self.merged.len(), self.plan.output_len);
        debug_assert_eq!(self.deleted.len(), deletions.len());
        debug_assert_eq!(incoming.len(), 0);

        drop(incoming);
        deletions.clear();
        *main = self.merged;
        self.deleted
    }
}

impl<K: Ord, V> DifferentialSortedArray<K, V> {
    /// Applies pending updates and asks all three buffers to release spare capacity.
    ///
    /// Shrinking runs after any successful merge, even when no updates were pending.
    pub(crate) fn compact(&mut self) {
        self.merge_pending();
        self.main.shrink_to_fit();
        // Compaction leaves these staging buffers empty, so shrinking releases
        // their backing allocations.
        self.insertions.shrink_to_fit();
        self.deletions.shrink_to_fit();
    }

    /// Merges pending updates into an exact-sized `main` buffer and trims
    /// oversized staging allocations to preserve `O(sqrt(n))` capacity overhead.
    ///
    /// Planning comparisons run before any entries move, and marked pairs are
    /// dropped only after the new `main` buffer and empty staging buffers are
    /// in place. A panic in either `Ord` or `Drop` therefore leaves the storage
    /// valid.
    pub(super) fn merge_pending(&mut self) {
        self.merge_pending_tracking(None);
    }

    /// Merges pending updates and optionally returns a staged insertion's final
    /// index in `main`.
    ///
    /// When `staged_index` is `Some`, it must refer to an existing entry in the
    /// insertion buffer.
    pub(super) fn merge_pending_tracking(&mut self, staged_index: Option<usize>) -> Option<usize> {
        if self.insertions.is_empty() && self.deletions.is_empty() {
            debug_assert!(staged_index.is_none());
            return None;
        }
        if self.main.is_empty() {
            merge_into_empty_main(&mut self.main, &mut self.insertions);
            trim_staging_capacity(&mut self.deletions, self.main.len());
            return staged_index;
        }

        let plan = MergePlan::build(
            &self.main,
            &self.deletions,
            self.insertions.iter().map(|(key, _)| key),
            self.insertions.len(),
        );
        let main_index = staged_index.map(|index| plan.insertion_positions[index]);
        let deleted = plan.prepare(self.deletions.len()).apply(
            &mut self.main,
            self.insertions.drain(..),
            &mut self.deletions,
        );
        trim_staging_capacity(&mut self.insertions, self.main.len());
        trim_staging_capacity(&mut self.deletions, self.main.len());
        drop(deleted);
        main_index
    }
}

pub(super) fn merge_into_empty_main<K, V>(main: &mut Vec<(K, V)>, insertions: &mut Vec<(K, V)>) {
    debug_assert!(main.is_empty());
    let mut taken = mem::take(insertions);
    taken.shrink_to_fit();
    *main = taken;
}

/// Trims an empty staging buffer to keep its capacity within `O(sqrt(n))`.
///
/// When `main` is empty, this releases the allocation. Otherwise, it shrinks
/// the buffer to the current staging limit only when capacity exceeds twice
/// that limit.
pub(super) fn trim_staging_capacity<T>(buf: &mut Vec<T>, main_len: usize) {
    debug_assert!(buf.is_empty());
    if mem::size_of::<T>() == 0 {
        return;
    }
    if main_len == 0 {
        buf.shrink_to_fit();
        return;
    }
    let limit = main_len.isqrt().max(MIN_BUF_SIZE);
    if buf.capacity() > limit.saturating_mul(2) {
        buf.shrink_to(limit);
    }
}
