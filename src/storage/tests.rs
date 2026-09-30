use std::borrow::Borrow;
use std::cell::Cell;
use std::cmp::Ordering;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::entry::Entry;
use super::{DifferentialSortedArray, MIN_BUF_SIZE, staging_len_at_limit};

#[path = "../../tests/common/mod.rs"]
mod common;

use common::{KeyState, PanicOnDrop, key_states};

struct ComparisonBomb<'a> {
    id: usize,
    panic_pair: &'a Cell<Option<[usize; 2]>>,
}

impl Borrow<usize> for ComparisonBomb<'_> {
    fn borrow(&self) -> &usize {
        &self.id
    }
}

impl PartialEq for ComparisonBomb<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ComparisonBomb<'_> {}

impl PartialOrd for ComparisonBomb<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ComparisonBomb<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let pair = [self.id.min(other.id), self.id.max(other.id)];
        assert_ne!(
            self.panic_pair.get(),
            Some(pair),
            "injected comparison panic"
        );
        self.id.cmp(&other.id)
    }
}

fn staging_capacities<K, V>(data: &DifferentialSortedArray<K, V>) -> (usize, usize) {
    (data.insertions.capacity(), data.deletions.capacity())
}

fn assert_quiescent_capacities<K, V>(data: &DifferentialSortedArray<K, V>) {
    assert!(data.insertions.is_empty());
    assert!(data.deletions.is_empty());
    assert_eq!(data.main.capacity(), data.main.len());
    if data.main.is_empty() {
        assert_eq!(data.insertions.capacity(), 0);
        assert_eq!(data.deletions.capacity(), 0);
    } else {
        let limit = data.main.len().isqrt().max(MIN_BUF_SIZE);
        assert!(data.insertions.capacity() <= 2 * limit);
        assert!(data.deletions.capacity() <= 2 * limit);
    }
}

fn assert_trimmed_staging<K, V>(
    data: &DifferentialSortedArray<K, V>,
    (pre_insertions, pre_deletions): (usize, usize),
) {
    assert_quiescent_capacities(data);
    assert!(data.insertions.capacity() < pre_insertions);
    assert!(data.deletions.capacity() < pre_deletions);
}

/// Builds compacted storage whose empty staging buffers both exceed `2 * MIN_BUF_SIZE`.
fn with_oversized_staging<V>(
    mut value: impl FnMut(usize) -> V,
) -> DifferentialSortedArray<usize, V> {
    let peak = (4 * MIN_BUF_SIZE).pow(2);
    let mut data = DifferentialSortedArray::new();
    for key in 0..peak {
        data.insert_with((key, value(key)), |_, _| ());
    }
    data.merge_pending();
    // Trigger one deletion compaction while `main` stays large enough that both
    // staging buffers remain above `2 * MIN_BUF_SIZE`.
    let removed = peak.isqrt();
    for key in (peak - removed..peak).rev() {
        assert!(data.remove_with(&key, |_, _| ()).is_some());
    }
    assert_quiescent_capacities(&data);
    assert!(data.insertions.capacity() > 2 * MIN_BUF_SIZE);
    assert!(data.deletions.capacity() > 2 * MIN_BUF_SIZE);
    data
}

#[test]
fn vacant_insert_returns_the_final_value_after_both_compaction_paths() {
    for has_main in [false, true] {
        let mut data = DifferentialSortedArray::new();
        if has_main {
            data.main = vec![(10, 10), (20, 20), (100, 100)];
            assert_eq!(data.remove_with(&20, |_, _| ()), Some(()));
        }
        for key in 200..200 + MIN_BUF_SIZE - 1 {
            data.insert_with((key, key), |_, _| ());
        }

        let Entry::Vacant(entry) = data.entry(20) else {
            panic!("expected an absent key");
        };
        *entry.insert(0) = 123;

        assert!(data.insertions.is_empty());
        assert!(data.deletions.is_empty());
        // The staged index was zero, but the nonempty-main merge moves it past key 10.
        assert_eq!(data.main[usize::from(has_main)], (20, 123));
        if has_main {
            assert_eq!(data.get_pair(&10), Some(&(10, 10)));
        }
    }
}

#[test]
fn emptying_via_retain_releases_main_capacity_before_rebuilding() {
    let mut data = DifferentialSortedArray::from_sorted_unique(
        (0..MIN_BUF_SIZE * MIN_BUF_SIZE)
            .map(|key| (key, key))
            .collect(),
    );
    let main_capacity = data.main.capacity();
    data.retain(|_, _| false);
    assert!(data.main.is_empty());
    assert_quiescent_capacities(&data);

    for key in (0..MIN_BUF_SIZE).rev() {
        data.insert_with((key, key), |_, _| ());
    }

    assert!(data.main.capacity() < main_capacity);
    assert_eq!(data.main.capacity(), MIN_BUF_SIZE);
    assert!(data.insertions.is_empty());
    assert!(
        data.main
            .iter()
            .copied()
            .eq((0..MIN_BUF_SIZE).map(|key| (key, key)))
    );
}

#[test]
fn batch_extension_compacts_only_on_actual_staging_growth() {
    let mut data =
        DifferentialSortedArray::from_sorted_unique((0..64).map(|id| (2 * id, 0)).collect());
    data.remove_with(&2, |_, _| ());
    data.insert_with((1, 0), |_, _| ());

    data.extend_pairs([(0, 1); MIN_BUF_SIZE].into_iter());
    assert_eq!(data.main.len(), 64);
    assert_eq!(data.main[0], (0, 1));
    assert_eq!(data.insertions, [(1, 0)]);
    assert_eq!(data.deletions, [1]);

    // Seven absent keys plus the existing staged key reach the limit exactly.
    data.extend_pairs(
        [0, 1, 2, 3, 5, 7, 9, 11, 13]
            .into_iter()
            .rev()
            .map(|id| (id, 2)),
    );
    assert_eq!(data.main.len(), 71);
    assert_quiescent_capacities(&data);
    assert_eq!(&data.main[..5], &[(0, 2), (1, 2), (2, 2), (3, 2), (4, 0)]);
    assert!(data.main.windows(2).all(|pair| pair[0].0 < pair[1].0));
}

#[test]
fn batch_extension_into_empty_main_trims_duplicate_heavy_input() {
    let mut data = DifferentialSortedArray::new();
    let unique = MIN_BUF_SIZE + 2;
    data.extend_pairs((0..unique * 8).map(|index| (index % unique, index)));
    assert_eq!(data.main.len(), unique);
    assert_quiescent_capacities(&data);

    // Adopting into an empty main buffer must also trim capacity when staging is nonempty.
    let mut staged_data = DifferentialSortedArray::new();
    staged_data.insert_with((0, 0), |_, _| ());
    staged_data.extend_pairs((0..unique * 8).map(|index| (index % unique, index)));
    assert_eq!(staged_data.main.len(), unique);
    assert_quiescent_capacities(&staged_data);
}

#[test]
fn batch_extension_trims_oversized_staging_on_all_compaction_paths() {
    let oversized = 4 * MIN_BUF_SIZE;
    let batch_len = MIN_BUF_SIZE + 2;

    for (has_main, has_staged) in [(false, false), (false, true), (true, true)] {
        let mut data = if has_main {
            DifferentialSortedArray::from_sorted_unique(
                (0..MIN_BUF_SIZE).map(|key| (key, key)).collect(),
            )
        } else {
            DifferentialSortedArray::new()
        };
        data.insertions.reserve_exact(oversized);
        data.deletions.reserve_exact(oversized);
        if has_main {
            assert_eq!(data.remove_with(&0, |_, _| ()), Some(()));
        }
        if has_staged {
            assert_eq!(data.insert_with((100, 100), |_, _| ()), None);
        }
        let before = staging_capacities(&data);
        assert!(before.0 > 2 * MIN_BUF_SIZE && before.1 > 2 * MIN_BUF_SIZE);

        data.extend_pairs((200..200 + batch_len).map(|key| (key, key)));
        assert_trimmed_staging(&data, before);
    }
}

#[test]
fn batch_extension_leaves_staging_unchanged_when_compaction_planning_panics() {
    let panic_pair = Cell::new(None);
    let key = |id| ComparisonBomb {
        id,
        panic_pair: &panic_pair,
    };
    let mut data = DifferentialSortedArray::from_sorted_unique(vec![(key(0), 0), (key(100), 0)]);
    data.insert_with((key(1), 0), |_, _| ());
    let batch = || (100..100 + 2 * MIN_BUF_SIZE).map(|id| (key(id), 1));
    // Only the compaction plan compares the existing staged key with main key 0.
    panic_pair.set(Some([0, 1]));
    assert!(catch_unwind(AssertUnwindSafe(|| data.extend_pairs(batch()))).is_err());
    assert_eq!(data.len(), 3);
    assert_eq!(data.get_pair(&100).map(|(_, value)| *value), Some(0));
    assert!(data.insertions.iter().map(|(key, _)| key.id).eq([1]));

    panic_pair.set(None);
    data.extend_pairs(batch());
    assert_eq!(data.len(), 2 + 2 * MIN_BUF_SIZE);
    assert!(data.insertions.is_empty());
    assert_eq!(data.get_pair(&100).map(|(_, value)| *value), Some(1));
}

#[test]
fn batch_extension_publishes_all_entries_before_dropping_replacements() {
    for len in [MIN_BUF_SIZE, MIN_BUF_SIZE + 1] {
        let mut data = DifferentialSortedArray::from_sorted_unique(vec![(0, PanicOnDrop(true))]);
        data.insert_with((1, PanicOnDrop(false)), |_, _| ());
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                data.extend_pairs((0..len).map(|id| (id, PanicOnDrop(false))));
            }))
            .is_err()
        );
        assert!(data.iter().map(|(key, _)| *key).eq(0..len));
        assert!(!data.get_pair(&0).unwrap().1.0);
        assert_eq!(data.insertions.is_empty(), len > MIN_BUF_SIZE);
    }
}

#[test]
fn vacant_insert_recovers_after_an_insertion_triggered_compaction_panic() {
    let panic_pair = Cell::new(None);
    let key = |id| ComparisonBomb {
        id,
        panic_pair: &panic_pair,
    };
    let mut data = DifferentialSortedArray::from_sorted_unique(vec![(key(0), 0), (key(100), 100)]);
    for id in 1..MIN_BUF_SIZE {
        assert_eq!(data.insert_with((key(id), id), |_, _| ()), None);
    }

    // Only the merge compares these existing keys; the triggering lookup
    // compares against the new key instead.
    panic_pair.set(Some([0, 1]));
    let trigger = MIN_BUF_SIZE;
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            data.insert_with((key(trigger), trigger), |_, _| ());
        }))
        .is_err()
    );
    assert_eq!(
        data.get_pair(&trigger).map(|(_, value)| *value),
        Some(trigger)
    );
    assert_eq!(data.insertions.len(), MIN_BUF_SIZE);

    let next = MIN_BUF_SIZE + 1;
    let Entry::Vacant(entry) = data.entry(key(next)) else {
        panic!("expected an absent key");
    };
    assert_eq!(entry.into_key().id, next);
    assert_eq!(data.insertions.len(), MIN_BUF_SIZE);

    let Entry::Vacant(entry) = data.entry(key(next)) else {
        panic!("expected an absent key");
    };
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            entry.insert(0);
        }))
        .is_err()
    );
    assert!(data.get_pair(&next).is_none());
    assert_eq!(data.insertions.len(), MIN_BUF_SIZE);

    panic_pair.set(None);
    // A cached slot at the end of full staging must be recomputed as slot zero.
    let Entry::Vacant(entry) = data.entry(key(next)) else {
        panic!("expected an absent key");
    };
    *entry.insert(0) = next;
    assert_eq!(data.main.len(), MIN_BUF_SIZE + 2);
    assert_eq!(data.insertions.len(), 1);
    assert_eq!(data.insertions[0].0.id, next);
    assert_eq!(data.get_pair(&next).map(|(_, value)| *value), Some(next));
    assert!(
        data.iter()
            .map(|(key, _)| key.id)
            .eq((0..=next).chain([100]))
    );
}

#[test]
fn compaction_matches_all_small_buffer_combinations() {
    for states in key_states::<6>() {
        let mut data = DifferentialSortedArray::new();
        let mut expected = Vec::new();
        for (key, state) in (0..).zip(states) {
            if state.has_deletion() {
                data.deletions.push(data.main.len());
            }
            if state.in_main() {
                data.main.push((key, "main"));
            }
            if state.in_staging() {
                data.insertions.push((key, "insertion"));
            }
            match state {
                KeyState::LiveMain => expected.push((key, "main")),
                KeyState::Staged | KeyState::Reinserted => expected.push((key, "insertion")),
                KeyState::Absent | KeyState::MarkedMain => {}
            }
        }

        let had_pending = !data.insertions.is_empty() || !data.deletions.is_empty();
        data.merge_pending();
        assert_eq!(data.main, expected);
        if had_pending {
            assert_eq!(data.main.capacity(), expected.len());
        }
        assert!(data.insertions.is_empty());
        assert!(data.deletions.is_empty());
    }
}

#[test]
fn endpoints_skip_edge_deletions_on_both_sides_of_the_scan_threshold() {
    let len = (MIN_BUF_SIZE + 2).pow(2);
    for count in [0, MIN_BUF_SIZE - 1, MIN_BUF_SIZE, MIN_BUF_SIZE + 1] {
        for front in 0..=count {
            for back in 0..=count - front {
                let mut data = DifferentialSortedArray::from_sorted_unique(
                    (1..=len).map(|index| (2 * index, ())).collect(),
                );
                let middle = count - front - back;
                for index in (0..front)
                    .chain(len / 2..len / 2 + middle)
                    .chain(len - back..len)
                {
                    assert_eq!(data.remove_with(&(2 * (index + 1)), |_, _| ()), Some(()));
                }
                assert_eq!(data.deletions.len(), count);

                data.insert_with((2 * (len / 2) + 1, ()), |_, _| ());
                assert_eq!(data.first_pair(), Some(&(2 * (front + 1), ())));
                assert_eq!(data.last_pair(), Some(&(2 * (len - back), ())));

                data.insert_with((1, ()), |_, _| ());
                data.insert_with((2 * len + 1, ()), |_, _| ());
                assert_eq!(data.first_pair(), Some(&(1, ())));
                assert_eq!(data.last_pair(), Some(&(2 * len + 1, ())));

                assert_eq!(data.remove_first_with(|&key, _| key), Some(1));
                assert_eq!(data.remove_last_with(|&key, _| key), Some(2 * len + 1));
                assert_eq!(data.remove_last_with(|&key, _| key), Some(2 * (len - back)));
                assert_eq!(data.remove_first_with(|&key, _| key), Some(2 * (front + 1)));
                assert_eq!(data.first_pair(), Some(&(2 * (front + 2), ())));
                assert_eq!(data.last_pair(), Some(&(2 * (len - back - 1), ())));
            }
        }
    }
}

#[test]
fn staging_check_matches_integer_sqrt_including_overflow_boundaries() {
    let max_square = usize::MAX.isqrt().pow(2);
    let main_lengths = (0usize..=4096).chain([max_square - 1, max_square, usize::MAX]);
    for main_len in main_lengths {
        let limit = main_len.isqrt().max(MIN_BUF_SIZE);
        for staging_len in [0, limit - 1, limit, limit + 1, usize::MAX - 1, usize::MAX] {
            assert_eq!(
                staging_len_at_limit(staging_len, main_len),
                staging_len >= limit,
                "staging_len={staging_len}, main_len={main_len}",
            );
        }
    }
}

#[test]
fn automatic_compaction_updates_the_limit_across_a_square_in_both_directions() {
    let higher_limit = MIN_BUF_SIZE + 2;
    let lower_limit = higher_limit - 1;
    let square = higher_limit.pow(2);
    let initial_len = square - 1;
    let grown_len = initial_len + lower_limit;
    let mut data = DifferentialSortedArray::from_sorted_unique(
        (0..initial_len).map(|key| (key, ())).collect(),
    );

    for key in initial_len..grown_len - 1 {
        assert_eq!(data.insert_with((key, ()), |_, _| ()), None);
    }
    // Logical length crossed the boundary, but main has not changed yet.
    assert!(data.len() >= square);
    assert_eq!(data.main.len(), initial_len);
    assert_eq!(data.insertions.len(), lower_limit - 1);
    assert!(!data.staging_at_limit());

    assert_eq!(data.insert_with((grown_len - 1, ()), |_, _| ()), None);
    assert_eq!(data.main.len(), grown_len);
    assert!(data.insertions.is_empty());
    assert!(!staging_len_at_limit(lower_limit, data.main.len()));

    for key in (0..higher_limit - 1).rev() {
        assert_eq!(data.remove_with(&key, |_, _| ()), Some(()));
    }
    assert!(data.len() < square);
    assert_eq!(data.main.len(), grown_len);
    assert_eq!(data.deletions.len(), higher_limit - 1);
    assert!(!data.staging_at_limit());

    assert_eq!(data.remove_with(&(higher_limit - 1), |_, _| ()), Some(()));
    assert!(data.deletions.is_empty());
    assert_eq!(data.main.len(), grown_len - higher_limit);
    assert!(staging_len_at_limit(lower_limit, data.main.len()));
    assert!(
        data.main
            .iter()
            .map(|(key, _)| *key)
            .eq(higher_limit..grown_len)
    );
}

#[test]
fn both_buffers_compact_at_the_limit_and_explicit_compaction_releases_staging() {
    let mut data =
        DifferentialSortedArray::from_sorted_unique((0..64).map(|key| (key, ())).collect());
    for key in 64..64 + MIN_BUF_SIZE - 1 {
        assert_eq!(data.insert_with((key, ()), |_, _| ()), None);
    }
    assert_eq!(data.main.len(), 64);
    assert_eq!(data.insertions.len(), MIN_BUF_SIZE - 1);
    data.insert_with((64 + MIN_BUF_SIZE - 1, ()), |_, _| ());
    assert_eq!(data.main.len(), 64 + MIN_BUF_SIZE);
    assert_eq!(data.main.capacity(), 64 + MIN_BUF_SIZE);
    assert!(data.insertions.is_empty());

    for key in (1..MIN_BUF_SIZE).rev() {
        assert_eq!(data.remove_with(&key, |_, _| ()), Some(()));
    }
    assert_eq!(data.main.len(), 64 + MIN_BUF_SIZE);
    assert_eq!(data.deletions.len(), MIN_BUF_SIZE - 1);
    data.remove_with(&0, |_, _| ());
    assert_eq!(data.main.len(), 64);
    assert_eq!(data.main.capacity(), 64);
    assert!(data.deletions.is_empty());

    let before = staging_capacities(&data);
    assert!(before.0 >= MIN_BUF_SIZE && before.1 >= MIN_BUF_SIZE);
    data.compact();
    assert_trimmed_staging(&data, before);
    assert_eq!(data.main.len(), 64);
}

#[test]
fn automatic_compaction_releases_empty_buffers_and_trims_oversized_staging() {
    let mut data = DifferentialSortedArray::from_sorted_unique(
        (0..MIN_BUF_SIZE).map(|key| (key, ())).collect(),
    );
    for key in 0..MIN_BUF_SIZE {
        assert_eq!(data.remove_with(&key, |_, _| ()), Some(()));
    }
    assert!(data.is_empty());
    assert_quiescent_capacities(&data);

    // Grow `main` large enough that insertions and subsequent removals each push
    // their staging buffer past `2 * MIN_BUF_SIZE`, then remove entries until
    // both staging buffers must shrink.
    let peak = (4 * MIN_BUF_SIZE).pow(2);
    for key in 0..peak {
        data.insert_with((key, ()), |_, _| ());
    }
    assert!(data.insertions.capacity() > 2 * MIN_BUF_SIZE);

    let mut saw_large_deletions = false;
    for key in 0..peak - MIN_BUF_SIZE {
        assert_eq!(data.remove_with(&key, |_, _| ()), Some(()));
        saw_large_deletions |= data.deletions.capacity() > 2 * MIN_BUF_SIZE;
    }
    assert!(saw_large_deletions);
    assert_quiescent_capacities(&data);
}

#[test]
fn conversions_clone_retain_and_split_off_do_not_leave_excess_capacity() {
    let mut input = Vec::with_capacity(128);
    for key in (0..10).rev() {
        input.push((key, key));
        input.push((key, key + 1));
    }
    let mut data = DifferentialSortedArray::from_unsorted(input);
    assert_eq!(data.main.len(), 10);
    assert_quiescent_capacities(&data);

    data.remove_with(&0, |_, _| ());
    data.insert_with((100, 100), |_, _| ());
    let cloned = data.clone();
    assert_eq!(cloned.main.len(), 10);
    assert_quiescent_capacities(&cloned);
    assert_eq!(staging_capacities(&cloned), (0, 0));

    for split_key in [10, 0] {
        let mut split_data = with_oversized_staging(|key| key);
        let before = staging_capacities(&split_data);
        let right = split_data.split_off(&split_key);
        assert_eq!(split_data.main.len(), split_key);
        assert_trimmed_staging(&split_data, before);
        assert_quiescent_capacities(&right);
    }

    for keep_below in [10, 0] {
        let mut retained = with_oversized_staging(|key| key);
        let before = staging_capacities(&retained);
        retained.retain(|&key, _| key < keep_below);
        assert_eq!(retained.main.len(), keep_below);
        assert_trimmed_staging(&retained, before);
    }
}

#[test]
fn capacity_invariants_hold_after_destructor_and_predicate_panics() {
    // Automatic compaction triggered by removing the final live entry must still
    // release all buffers when a marked entry panics on drop.
    let mut emptied = DifferentialSortedArray::from_sorted_unique(
        (0..MIN_BUF_SIZE)
            .map(|key| (key, PanicOnDrop(key == 0)))
            .collect(),
    );
    for key in 0..MIN_BUF_SIZE - 1 {
        assert!(emptied.remove_with(&key, |_, _| ()).is_some());
    }
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            emptied.remove_with(&(MIN_BUF_SIZE - 1), |_, _| ());
        }))
        .is_err()
    );
    assert!(emptied.is_empty());
    assert_quiescent_capacities(&emptied);

    // Explicit `compact` installs exact-sized `main` and trims oversized staging
    // before dropping marked entries.
    let mut compacted = DifferentialSortedArray::from_sorted_unique(
        (0..MIN_BUF_SIZE + 2)
            .map(|key| (key, PanicOnDrop(key == 0)))
            .collect(),
    );
    compacted.insertions.reserve_exact(4 * MIN_BUF_SIZE);
    compacted.deletions.reserve_exact(4 * MIN_BUF_SIZE);
    let before = staging_capacities(&compacted);
    assert!(compacted.remove_with(&0, |_, _| ()).is_some());
    assert!(catch_unwind(AssertUnwindSafe(|| compacted.compact())).is_err());
    assert_eq!(compacted.main.len(), MIN_BUF_SIZE + 1);
    assert_trimmed_staging(&compacted, before);

    // `extend_pairs` on `Commit::ApplyMerge` must trim `self.insertions` and
    // `self.deletions` before a marked entry's destructor can unwind.
    let mut extended = DifferentialSortedArray::from_sorted_unique(
        (0..256).map(|key| (key, PanicOnDrop(key == 0))).collect(),
    );
    extended.insertions.reserve_exact(32);
    extended.deletions.reserve_exact(32);
    let before = staging_capacities(&extended);
    // Simulate a prior failed compaction at `B(256) == 16`, so adding one new
    // key via a 16-entry batch shrinks `main` to 241 (`2 * B(241) == 30 < 32`).
    extended.deletions.extend(0..16);
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            extended.extend_pairs(
                (16..31)
                    .map(|key| (key, PanicOnDrop(false)))
                    .chain([(1000, PanicOnDrop(false))]),
            );
        }))
        .is_err()
    );
    assert_eq!(extended.main.len(), 241);
    assert!(extended.get_pair(&1000).is_some());
    assert_trimmed_staging(&extended, before);

    // `retain` must shrink `main` and trim oversized staging buffers when its
    // predicate unwinds.
    let mut pred_panic = with_oversized_staging(|key| key);
    let len = pred_panic.main.len();
    let before = staging_capacities(&pred_panic);
    let panic_at = len - 10;
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            pred_panic.retain(|&key, _| {
                assert_ne!(key, panic_at, "injected retain predicate panic");
                false
            });
        }))
        .is_err()
    );
    assert_eq!(pred_panic.main.len(), len - panic_at);
    assert_trimmed_staging(&pred_panic, before);

    // `retain` must also trim on destructor panics, both when entries survive
    // and when the final entry panics and leaves `main` empty.
    for arm_offset in [10, 1] {
        let mut drop_panic = with_oversized_staging(|_| PanicOnDrop(false));
        let len = drop_panic.main.len();
        let before = staging_capacities(&drop_panic);
        let armed = len - arm_offset;
        drop_panic.get_value_mut(&armed).unwrap().0 = true;
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                drop_panic.retain(|_, _| false);
            }))
            .is_err()
        );
        assert_eq!(drop_panic.main.len(), arm_offset - 1);
        assert_trimmed_staging(&drop_panic, before);
    }
}

#[test]
fn zero_sized_entries_compact_and_trim_without_panicking() {
    let mut data = DifferentialSortedArray::new();
    assert_eq!(data.insert_with(((), ()), |_, _| ()), None);
    data.compact();
    assert_eq!(data.len(), 1);

    // Removing and reinserting exercises `PreparedMerge::apply` and
    // `trim_staging_capacity` on zero-sized entries with `output_len > 0`.
    assert_eq!(data.remove_with(&(), |_, _| ()), Some(()));
    assert_eq!(data.insert_with(((), ()), |_, _| ()), None);
    data.merge_pending();
    assert_eq!(data.len(), 1);

    data.retain(|_, _| true);
    assert_eq!(data.len(), 1);
    let mut right = data.split_off(&());
    assert!(data.is_empty());
    assert_eq!(right.len(), 1);
    right.retain(|_, _| false);
    assert!(right.is_empty());

    assert_eq!(data.insert_with(((), ()), |_, _| ()), None);
    data.compact();
    assert_eq!(data.remove_with(&(), |_, _| ()), Some(()));
    data.compact();
    assert!(data.is_empty());
}

#[test]
fn a_failed_automatic_merge_keeps_the_update_but_retries_before_growing_staging() {
    let panic_pair = Cell::new(None);
    let key = |id| ComparisonBomb {
        id,
        panic_pair: &panic_pair,
    };
    let mut data = DifferentialSortedArray::from_sorted_unique(
        (0..MIN_BUF_SIZE + 2).map(|id| (key(id), ())).collect(),
    );
    data.insert_with((key(100), ()), |_, _| ());
    for id in 0..MIN_BUF_SIZE - 1 {
        data.remove_with(&id, |_, _| ());
    }

    // Borrowed lookups compare `usize` values, so only the merge compares `ComparisonBomb` keys.
    panic_pair.set(Some([MIN_BUF_SIZE, 100]));
    let trigger = MIN_BUF_SIZE - 1;
    assert!(catch_unwind(AssertUnwindSafe(|| data.remove_with(&trigger, |_, _| ()))).is_err());
    assert!(data.get_pair(&trigger).is_none());
    assert_eq!(data.deletions.len(), MIN_BUF_SIZE);
    assert_eq!(data.insertions.len(), 1);

    assert!(catch_unwind(AssertUnwindSafe(|| data.compact())).is_err());
    assert!(
        data.main
            .iter()
            .enumerate()
            .all(|(index, (key, _))| index == key.id)
    );
    assert!(data.deletions.iter().copied().eq(0..MIN_BUF_SIZE));
    assert_eq!(data.insertions[0].0.id, 100);

    let next = MIN_BUF_SIZE;
    let called = Cell::new(false);
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            data.remove_with(&next, |_, _| called.set(true));
        }))
        .is_err()
    );
    assert!(!called.get());
    assert!(data.get_pair(&next).is_some());

    panic_pair.set(None);
    assert_eq!(data.remove_with(&next, |key, _| key.id), Some(next));
    assert_eq!(data.main.len(), 3);
    assert_eq!(data.deletions, [0]);
    assert!(data.insertions.is_empty());
    assert!(data.get_pair(&next).is_none());
    assert!(data.get_pair(&100).is_some());
}

#[test]
fn endpoint_removal_reselects_after_retrying_failed_compaction() {
    let panic_pair = Cell::new(None);
    let key = |id| ComparisonBomb {
        id,
        panic_pair: &panic_pair,
    };
    let mut data = DifferentialSortedArray::from_sorted_unique(
        (0..MIN_BUF_SIZE + 2).map(|id| (key(id), ())).collect(),
    );
    data.insert_with((key(100), ()), |_, _| ());
    for id in 0..MIN_BUF_SIZE - 1 {
        data.remove_with(&id, |_, _| ());
    }

    // Only the merge reaches this pair; endpoint selection compares the first live key with 100.
    panic_pair.set(Some([MIN_BUF_SIZE + 1, 100]));
    let trigger = MIN_BUF_SIZE - 1;
    assert!(catch_unwind(AssertUnwindSafe(|| data.remove_first_with(|_, _| ()))).is_err());
    assert!(data.get_pair(&trigger).is_none());
    assert_eq!(data.deletions.len(), MIN_BUF_SIZE);

    let called = Cell::new(false);
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            data.remove_first_with(|_, _| called.set(true));
        }))
        .is_err()
    );
    assert!(!called.get());
    assert!(data.get_pair(&MIN_BUF_SIZE).is_some());

    panic_pair.set(None);
    assert_eq!(data.remove_first_with(|key, _| key.id), Some(MIN_BUF_SIZE));
    assert_eq!(data.deletions, [0]);
    assert!(data.insertions.is_empty());
    assert_eq!(
        data.first_pair().map(|(key, ())| key.id),
        Some(MIN_BUF_SIZE + 1)
    );
}

#[test]
fn compaction_publishes_the_new_state_before_dropping_marked_entries() {
    let mut data = DifferentialSortedArray::from_sorted_unique(vec![
        (0, PanicOnDrop(true)),
        (2, PanicOnDrop(false)),
    ]);
    data.remove_with(&0, |_, _| ());
    data.insert_with((1, PanicOnDrop(false)), |_, _| ());

    assert!(catch_unwind(AssertUnwindSafe(|| data.compact())).is_err());
    assert!(data.main.iter().map(|(key, _)| *key).eq([1, 2]));
    assert_quiescent_capacities(&data);
    assert!(data.get_pair(&0).is_none());
    assert!(data.get_pair(&1).is_some());
    assert!(
        data.insert_with((3, PanicOnDrop(false)), |_, _| ())
            .is_none()
    );
    data.compact();
}
