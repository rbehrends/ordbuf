mod common;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Debug;
use std::iter::FusedIterator;
use std::ops::Bound::{self, Excluded, Included, Unbounded};
use std::panic::{AssertUnwindSafe, catch_unwind};

use ordbuf::{DSAMap, DSASet};

use common::{CountedDrop, CountedKey, KeyState, PanicOnDrop, key_states};

fn check_mixed_ends<I>(iter: I, expected: impl IntoIterator<Item = I::Item>, schedule: usize)
where
    I: IntoIterator,
    I::IntoIter: DoubleEndedIterator + ExactSizeIterator + FusedIterator,
    I::Item: PartialEq + Debug,
{
    let mut iter = iter.into_iter();
    let mut expected = expected.into_iter().collect::<VecDeque<_>>();
    let len = expected.len();
    for step in 0..len {
        assert_eq!(iter.len(), expected.len());
        assert_eq!(iter.size_hint(), (expected.len(), Some(expected.len())));
        if schedule >> (step % usize::BITS as usize) & 1 == 0 {
            assert_eq!(iter.next(), expected.pop_front());
        } else {
            assert_eq!(iter.next_back(), expected.pop_back());
        }
    }
    assert_eq!(iter.len(), 0);
    assert_eq!(iter.size_hint(), (0, Some(0)));
    assert_eq!(iter.next_back(), None);
    assert_eq!(iter.next(), None);
    assert_eq!(iter.next_back(), None);
}

#[test]
fn mixed_ends_match_every_small_buffer_state() {
    for states in key_states::<5>() {
        let mut map = DSAMap::new();
        let mut deleted = Vec::new();
        let mut inserted = Vec::new();
        let mut expected = BTreeMap::new();
        for (key, state) in (0..).zip(states) {
            if state.in_main() {
                map.insert(key, "main");
            }
            if state.has_deletion() {
                deleted.push(key);
            }
            if state.in_staging() {
                inserted.push(key);
            }
            match state {
                KeyState::LiveMain => expected.insert(key, "main"),
                KeyState::Staged | KeyState::Reinserted => expected.insert(key, "inserted"),
                KeyState::Absent | KeyState::MarkedMain => None,
            };
        }
        map.compact();
        for key in deleted {
            assert!(map.remove(&key));
        }
        for key in inserted {
            assert_eq!(map.insert(key, "inserted"), None);
        }

        assert_eq!(map.first_key_value(), expected.first_key_value());
        assert_eq!(map.last_key_value(), expected.last_key_value());
        for schedule in 0..1 << expected.len() {
            check_mixed_ends(&map, &expected, schedule);
        }
    }
}

#[test]
fn shared_map_iterators_clone_without_cloneable_keys_or_values() {
    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct Item(i32);

    let mut map: DSAMap<_, _> = (0..=5).map(|i| (Item(2 * i), Item(10 + 2 * i))).collect();
    for key in [0, 4, 10] {
        assert!(map.remove(&Item(key)));
    }
    map.insert(Item(3), Item(13));
    map.insert(Item(11), Item(21));

    let mut iter = map.iter();
    assert_eq!(iter.next(), Some((&Item(2), &Item(12))));
    assert_eq!(iter.next_back(), Some((&Item(11), &Item(21))));
    let cloned = iter.clone();
    let remaining = [
        (&Item(3), &Item(13)),
        (&Item(6), &Item(16)),
        (&Item(8), &Item(18)),
    ];
    check_mixed_ends(iter, remaining, 0b010);
    check_mixed_ends(cloned, remaining, 0b101);

    let range = map.range(Item(3)..Item(8));
    assert!(range.clone().eq(range));
    let keys = map.keys();
    assert!(keys.clone().eq(keys));
    let values = map.values();
    assert!(values.clone().eq(values));
}

#[test]
fn iterator_debug_shows_remaining_live_items_without_advancing() {
    let mut map = DSAMap::from([(0, 0), (2, 20), (4, 40), (6, 60), (8, 80)]);
    assert!(map.remove(&0));
    assert!(map.remove(&4));
    map.insert(3, 30);
    map.insert(9, 90);

    let mut shared = map.iter();
    assert_eq!(shared.next(), Some((&2, &20)));
    assert_eq!(shared.next_back(), Some((&9, &90)));
    assert_eq!(format!("{shared:?}"), "Iter([(3, 30), (6, 60), (8, 80)])");
    assert_eq!(shared.next(), Some((&3, &30)));
    assert_eq!(
        format!("{:?}", map.range(3..8)),
        "Range([(3, 30), (6, 60)])"
    );
    assert_eq!(
        format!("{:?}", map.iter_mut()),
        "IterMut([(2, 20), (3, 30), (6, 60), (8, 80), (9, 90)])"
    );

    let mut range = map.range_mut(3..=9);
    assert_eq!(range.next_back().map(|(key, _)| *key), Some(9));
    assert_eq!(
        format!("{range:?}"),
        "RangeMut([(3, 30), (6, 60), (8, 80)])"
    );
    *range.next().unwrap().1 += 1;
    assert_eq!(map.get(&3), Some(&31));

    let mut owning = map.into_iter();
    assert_eq!(owning.next(), Some((2, 20)));
    assert_eq!(owning.next_back(), Some((9, 90)));
    assert_eq!(
        format!("{owning:?}"),
        "IntoIter([(3, 31), (6, 60), (8, 80)])"
    );
    assert!(owning.eq([(3, 31), (6, 60), (8, 80)]));
}

#[test]
fn projected_iterator_debug_does_not_require_debug_for_hidden_fields() {
    let drops = [const { Cell::new(0) }; 3];
    let mut map = DSAMap::from([
        (1, CountedDrop(&drops[0])),
        (2, CountedDrop(&drops[1])),
        (3, CountedDrop(&drops[2])),
    ]);
    assert!(map.remove(&2));
    assert_eq!(format!("{:?}", map.keys()), "Keys([1, 3])");
    let keys = map.into_keys();
    assert_eq!(format!("{keys:?}"), "IntoKeys([1, 3])");
    assert_eq!(drops.each_ref().map(Cell::get), [0; 3]);
    assert!(keys.eq([1, 3]));
    assert_eq!(drops.each_ref().map(Cell::get), [1; 3]);

    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    struct HiddenKey(i32);

    let mut map = DSAMap::from([(HiddenKey(1), 10), (HiddenKey(2), 20)]);
    assert_eq!(format!("{:?}", map.values()), "Values([10, 20])");
    assert_eq!(format!("{:?}", map.values_mut()), "ValuesMut([10, 20])");
    assert_eq!(format!("{:?}", map.into_values()), "IntoValues([10, 20])");
}

fn valid_bounds(lo: Bound<i32>, hi: Bound<i32>) -> bool {
    match (lo, hi) {
        (Unbounded, _) | (_, Unbounded) => true,
        (Excluded(lo), Excluded(hi)) => lo < hi,
        (Included(lo) | Excluded(lo), Included(hi) | Excluded(hi)) => lo <= hi,
    }
}

#[test]
fn ranges_match_btree_for_each_valid_bound_pair() {
    let mut map = DSAMap::new();
    let mut expected = BTreeMap::new();
    for key in (0..=10).step_by(2) {
        map.insert(key, key * 10);
        expected.insert(key, key * 10);
    }
    map.compact();
    for key in [0, 4, 6, 10] {
        assert!(map.remove(&key));
        expected.remove(&key);
    }
    for key in [1, 3, 4, 9, 11] {
        map.insert(key, -key);
        expected.insert(key, -key);
    }

    let bounds: Vec<_> = std::iter::once(Unbounded)
        .chain((-1..=12).flat_map(|n| [Included(n), Excluded(n)]))
        .collect();
    for &start in &bounds {
        for &end in &bounds {
            if valid_bounds(start, end) {
                let range = (start, end);
                check_mixed_ends(map.range(range), expected.range(range), 0b0101_0101);
            }
        }
    }
}

#[test]
fn invalid_ranges_panic_even_on_empty_collections() {
    let mut map = DSAMap::<i32, ()>::new();
    let set = DSASet::<i32>::new();
    for range in [(Included(8), Included(2)), (Excluded(3), Excluded(3))] {
        assert!(catch_unwind(|| map.range(range)).is_err());
        assert!(catch_unwind(|| set.range(range)).is_err());
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                map.range_mut(range);
            }))
            .is_err()
        );
    }
}

#[test]
fn borrowed_mutable_range_yields_disjoint_values_from_both_buffers() {
    let mut map = DSAMap::new();
    for key in ["b", "d", "f", "h"] {
        map.insert(key.to_string(), 0);
    }
    map.compact();
    assert!(map.remove("b"));
    assert!(map.remove("f"));
    for key in ["c", "f", "g"] {
        map.insert(key.to_string(), 1);
    }

    let mut range = map.range_mut::<str, _>((Included("c"), Excluded("h")));
    assert_eq!(range.len(), 4);
    let (c, cv) = range.next().unwrap();
    let (g, gv) = range.next_back().unwrap();
    let (d, dv) = range.next().unwrap();
    let (f, fv) = range.next_back().unwrap();
    assert_eq!(range.len(), 0);
    assert!(range.next().is_none());
    assert_eq!(
        [c.as_str(), d.as_str(), f.as_str(), g.as_str()],
        ["c", "d", "f", "g"]
    );
    *cv = 10;
    *dv = 20;
    *fv = 30;
    *gv = 40;

    for (_, value) in &mut map {
        *value += 1;
    }
    let mut values = map.values_mut();
    assert_eq!(values.len(), 5);
    *values.next_back().unwrap() = 50;
    check_mixed_ends(map.values(), [&11, &21, &31, &41, &50], 0b0101);
    check_mixed_ends(
        map.keys().map(String::as_str),
        ["c", "d", "f", "g", "h"],
        0b1010,
    );
    check_mixed_ends(map.into_values(), [11, 21, 31, 41, 50], 0b0011);
}

#[test]
fn count_and_last_use_remaining_length_and_back_cursor() {
    let comparisons = Cell::new(0);
    let key = |id| CountedKey {
        id,
        comparisons: &comparisons,
    };
    let mut map: DSAMap<_, _> = (0..32).map(|idx| (key(2 * idx), 2 * idx)).collect();
    assert!(map.remove(&key(60)));
    assert!(map.remove(&key(62)));
    map.insert(key(1), 1);
    map.insert(key(59), 59);

    let mut range = map.range(key(0)..=key(62));
    assert_eq!(range.next().unwrap().0.id, 0);
    assert_eq!(range.next_back().unwrap().0.id, 59);
    comparisons.set(0);
    assert_eq!(range.count(), 30);
    assert_eq!(comparisons.get(), 0);

    assert_eq!(Iterator::last(map.keys()).unwrap().id, 59);
    assert_eq!(comparisons.get(), 1);

    let mut range = map.range_mut(key(0)..=key(62));
    assert_eq!(range.next_back().unwrap().0.id, 59);
    comparisons.set(0);
    let (last_key, value) = Iterator::last(range).unwrap();
    assert_eq!(last_key.id, 58);
    assert_eq!(comparisons.get(), 1);
    *value = 580;
    assert_eq!(map.get(&key(58)), Some(&580));
}

#[test]
fn owning_iterator_yields_live_nonclone_values_and_drops_every_entry_once() {
    let drops = [const { Cell::new(0) }; 7];
    let mut map = DSAMap::new();
    for (key, counter) in drops[..5].iter().enumerate() {
        map.insert(key, CountedDrop(counter));
    }
    map.compact();
    assert!(map.remove(&0));
    assert!(map.remove(&4));
    map.insert(4, CountedDrop(&drops[5]));
    map.insert(5, CountedDrop(&drops[6]));

    let mut iter = map.into_iter();
    assert!(drops.iter().all(|count| count.get() == 0));
    assert_eq!(iter.len(), 5);
    let first = iter.next().unwrap();
    let last = iter.next_back().unwrap();
    assert_eq!((first.0, last.0), (1, 5));
    assert_eq!(iter.len(), 3);
    assert_eq!(drops[0].get(), 1);
    drop(iter);
    assert_eq!(drops.each_ref().map(Cell::get), [1, 0, 1, 1, 1, 1, 0]);
    drop((first, last));
    assert!(drops.iter().all(|count| count.get() == 1));
}

#[test]
fn owning_count_and_last_drop_unreturned_values() {
    let drops = [const { Cell::new(0) }; 4];
    let make_map = || {
        let mut map = DSAMap::from([
            (0, CountedDrop(&drops[0])),
            (4, CountedDrop(&drops[1])),
            (6, CountedDrop(&drops[2])),
        ]);
        assert!(map.remove(&6));
        map.insert(2, CountedDrop(&drops[3]));
        map
    };

    assert_eq!(make_map().into_keys().count(), 3);
    assert_eq!(drops.each_ref().map(Cell::get), [1; 4]);

    let last = Iterator::last(make_map().into_values()).unwrap();
    assert_eq!(drops.each_ref().map(Cell::get), [2, 1, 2, 2]);
    drop(last);
    assert_eq!(drops.each_ref().map(Cell::get), [2; 4]);
}

#[test]
fn owning_iterator_can_resume_after_a_marked_destructor_panics() {
    // Check both ends since they share the cursor but update different boundaries.
    for mark in [0, 3] {
        let mut map = DSAMap::new();
        for key in [0, 1, 3] {
            map.insert(key, PanicOnDrop(key == mark));
        }
        map.compact();
        assert!(map.remove(&mark));
        map.insert(2, PanicOnDrop(false));
        let mut iter = map.into_iter();
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                if mark == 0 {
                    iter.next();
                } else {
                    iter.next_back();
                }
            }))
            .is_err()
        );
        let expected = if mark == 0 { [1, 2, 3] } else { [0, 1, 2] };
        check_mixed_ends(iter.map(|(key, _)| key), expected, 0b0101);
    }
}

#[test]
fn owning_keys_and_set_traversal_merge_buffered_entries() {
    let mut map = DSAMap::new();
    map.insert(1, ());
    map.insert(3, ());
    map.compact();
    map.remove(&1);
    map.insert(2, ());
    check_mixed_ends(map.into_keys(), [2, 3], 0b01);

    let mut set = DSASet::new();
    let mut expected = BTreeSet::new();
    for key in ["apple", "banana", "date", "fig"] {
        set.insert(key.to_string());
        expected.insert(key.to_string());
    }
    set.compact();
    for key in ["apple", "date", "fig"] {
        assert!(set.remove(key));
        expected.remove(key);
    }
    for key in ["cherry", "date", "elderberry"] {
        set.insert(key.to_string());
        expected.insert(key.to_string());
    }

    assert_eq!(set.first(), expected.first());
    assert_eq!(set.last(), expected.last());
    let bounds = (Excluded("banana"), Included("date"));
    check_mixed_ends(
        set.range::<str, _>(bounds),
        expected.range::<str, _>(bounds),
        0b01,
    );
    check_mixed_ends(&set, &expected, 0b1010);
    check_mixed_ends(set, expected, 0b0101);
}
