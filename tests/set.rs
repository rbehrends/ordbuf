use std::cell::Cell;
use std::collections::BTreeSet;
use std::iter::FusedIterator;

use ordbuf::DSASet;
use ordbuf::set::{Difference, Intersection, SymmetricDifference, Union};

mod common;

use common::{CountedKey, KeyState, Keyed, key_states};

#[test]
fn insertion_replacement_and_reinsertion_use_the_expected_representative() {
    let mut set = DSASet::new();
    let key = |label| Keyed(2, label);
    assert!(set.insert(key("original")));
    set.compact();
    assert!(!set.insert(key("duplicate")));
    assert_eq!(set.get(&2).unwrap().1, "original");

    assert_eq!(set.replace(key("replacement")).unwrap().1, "original");
    assert_eq!(set.remove_with(&2, |key| key.1), Some("replacement"));
    assert!(set.is_empty());
    assert!(set.insert(key("reinserted")));
    set.compact();
    assert_eq!(set.get(&2).unwrap().1, "reinserted");
}

#[test]
fn endpoint_removal_uses_live_representatives_in_sorted_order() {
    let mut set = DSASet::from([0, 1, 3, 5, 6].map(|id| Keyed(id, "main")));
    for id in [0, 1, 6] {
        assert!(set.remove(&id));
    }
    assert!(set.insert(Keyed(0, "reinserted")));
    assert!(set.insert(Keyed(7, "staged")));

    let describe = |&Keyed(id, label): &Keyed<i32, &'static str>| (id, label);
    assert_eq!(set.remove_first_with(describe), Some((0, "reinserted")));
    assert_eq!(set.remove_last_with(describe), Some((7, "staged")));
    assert_eq!(set.len(), 2);
    assert!(set.remove_first());
    assert_eq!(set.first().map(describe), Some((5, "main")));
    assert!(set.remove_last());

    assert!(set.is_empty());
    assert!(!set.remove_first());
    assert!(!set.remove_last());
    assert_eq!(
        set.remove_first_with(|_| panic!("called on empty set")),
        None::<()>
    );
    assert_eq!(
        set.remove_last_with(|_| panic!("called on empty set")),
        None::<()>
    );
}

#[test]
fn point_and_bulk_operations_match_btree_set() {
    let mut actual = DSASet::default();
    let mut expected = BTreeSet::new();
    for step in 0..160 {
        let value = (step * 73) % 113;
        assert_eq!(actual.insert(value), expected.insert(value));
        if step % 3 == 0 {
            assert_eq!(actual.remove(&(value / 2)), expected.remove(&(value / 2)));
        }
        if (step + 1) % 47 == 0 {
            let low = value.min(56);
            let high = value.max(56);
            let check_traversal = |actual: &DSASet<_>| {
                assert_eq!(actual.len(), expected.len());
                assert_eq!(actual.first(), expected.first());
                assert_eq!(actual.last(), expected.last());
                assert!(actual.iter().eq(expected.iter()));
                assert!(actual.iter().rev().eq(expected.iter().rev()));
                assert!(actual.range(low..=high).eq(expected.range(low..=high)));
            };
            check_traversal(&actual);
            actual.compact();
            check_traversal(&actual);
        }
    }

    actual.retain(|value| value % 2 == 0);
    expected.retain(|value| value % 2 == 0);
    let mut actual_upper = actual.split_off(&48);
    let expected_upper = expected.split_off(&48);
    assert_eq!(actual.len(), expected.len());
    assert_eq!(actual_upper.len(), expected_upper.len());
    for value in 0..113 {
        assert_eq!(actual.contains(&value), expected.contains(&value));
        assert_eq!(actual_upper.get(&value), expected_upper.get(&value));
    }
    actual_upper.clear();
    assert!(actual_upper.is_empty());
}

#[test]
fn set_algebra_matches_btree_for_every_small_buffer_pair() {
    let fixtures: Vec<_> = key_states::<3>()
        .map(|states| {
            let mut set = DSASet::new();
            let mut expected = BTreeSet::new();
            let mut staged = Vec::new();
            let mut deleted = Vec::new();
            for (value, state) in (0..).zip(states) {
                if state.in_main() {
                    set.insert(value);
                }
                if state.has_deletion() {
                    deleted.push(value);
                }
                if state.in_staging() {
                    staged.push(value);
                }
                if matches!(
                    state,
                    KeyState::LiveMain | KeyState::Staged | KeyState::Reinserted
                ) {
                    expected.insert(value);
                }
            }
            set.compact();
            for value in deleted {
                assert!(set.remove(&value));
            }
            for value in staged {
                assert!(set.insert(value));
            }
            (set, expected)
        })
        .collect();

    fn check<I: FusedIterator>(mut actual: I, expected: impl IntoIterator<Item = I::Item>)
    where
        I::Item: Eq + std::fmt::Debug,
    {
        for item in expected {
            assert_eq!(actual.next(), Some(item));
        }
        assert_eq!(actual.next(), None);
        assert_eq!(actual.next(), None);
    }

    for (left, expected_left) in &fixtures {
        for (right, expected_right) in &fixtures {
            check(
                left.difference(right),
                expected_left.difference(expected_right),
            );
            check(
                left.intersection(right),
                expected_left.intersection(expected_right),
            );
            check(
                left.symmetric_difference(right),
                expected_left.symmetric_difference(expected_right),
            );
            check(left.union(right), expected_left.union(expected_right));
            assert_eq!(
                left.is_disjoint(right),
                expected_left.is_disjoint(expected_right)
            );
            assert_eq!(
                left.is_subset(right),
                expected_left.is_subset(expected_right)
            );
            assert_eq!(
                left.is_superset(right),
                expected_left.is_superset(expected_right)
            );
        }
    }
}

#[test]
fn union_and_intersection_keep_the_left_live_representative() {
    let mut left = DSASet::new();
    let mut right = DSASet::new();
    left.insert(Keyed(2, "marked"));
    left.compact();
    assert!(left.remove(&2));
    left.insert(Keyed(2, "left"));
    right.insert(Keyed(2, "right"));
    right.compact();
    left.insert(Keyed(1, "other"));

    assert_eq!(
        left.intersection(&right)
            .map(|key| key.1)
            .collect::<Vec<_>>(),
        ["left"]
    );
    assert_eq!(
        right
            .intersection(&left)
            .map(|key| key.1)
            .collect::<Vec<_>>(),
        ["right"]
    );
    assert_eq!(
        left.union(&right).map(|key| key.1).collect::<Vec<_>>(),
        ["other", "left"]
    );
    assert_eq!(
        right.union(&left).map(|key| key.1).collect::<Vec<_>>(),
        ["other", "right"]
    );
    assert_eq!(
        left.symmetric_difference(&right)
            .map(|key| key.1)
            .collect::<Vec<_>>(),
        ["other"]
    );

    assert!(left.remove(&1));
    assert_eq!(
        left.intersection(&right).next().map(|key| key.1),
        Some("left")
    );
}

#[test]
fn set_algebra_iterator_types_implement_clone_without_ordered_values() {
    struct Unordered;
    fn assert_clone<T: Clone>() {}

    assert_clone::<Difference<'_, Unordered>>();
    assert_clone::<Intersection<'_, Unordered>>();
    assert_clone::<SymmetricDifference<'_, Unordered>>();
    assert_clone::<Union<'_, Unordered>>();
}

#[test]
fn shared_set_iterators_clone_without_cloneable_values() {
    struct NonClone;

    fn check<'a>(mut iter: impl Iterator<Item = &'a Keyed<i32, NonClone>> + Clone, ids: &[i32]) {
        let fresh = iter.clone();
        assert_eq!(iter.next().map(|key| key.0), ids.first().copied());
        let tail = iter.clone();
        assert!(fresh.map(|key| key.0).eq(ids.iter().copied()));
        assert!(iter.map(|key| key.0).eq(ids.iter().copied().skip(1)));
        assert!(tail.map(|key| key.0).eq(ids.iter().copied().skip(1)));
    }

    let tagged = |id| Keyed(id, NonClone);
    let left = DSASet::from([0, 2, 4].map(tagged));
    let right = DSASet::from([1, 2, 3].map(tagged));
    let singleton = DSASet::from([tagged(2)]);

    check(left.iter(), &[0, 2, 4]);
    check(left.range(1..4), &[2]);
    check(left.difference(&right), &[0, 4]);
    check(left.intersection(&right), &[2]);
    check(left.intersection(&singleton), &[2]);
    check(left.symmetric_difference(&right), &[0, 1, 3, 4]);
    check(left.union(&right), &[0, 1, 2, 3, 4]);
}

#[test]
fn set_iterator_debug_shows_remaining_live_items() {
    let mut left = DSASet::from([1, 3, 7, 9]);
    assert!(left.remove(&7));
    assert!(left.insert(5));
    let right = DSASet::from([2, 3, 4, 5]);

    assert_eq!(format!("{:?}", left.iter()), "Iter([1, 3, 5, 9])");
    assert_eq!(format!("{:?}", left.range(3..9)), "Range([3, 5])");
    assert_eq!(
        format!("{:?}", left.difference(&right)),
        "Difference([1, 9])"
    );
    assert_eq!(
        format!("{:?}", left.intersection(&right)),
        "Intersection([3, 5])"
    );
    assert_eq!(
        format!("{:?}", left.symmetric_difference(&right)),
        "SymmetricDifference([1, 2, 4, 9])"
    );

    let mut union = left.union(&right);
    assert_eq!(union.next(), Some(&1));
    assert_eq!(format!("{union:?}"), "Union([2, 3, 4, 5, 9])");
    assert_eq!(union.next(), Some(&2));

    let mut owning = left.into_iter();
    assert_eq!(owning.next_back(), Some(9));
    assert_eq!(format!("{owning:?}"), "IntoIter([1, 3, 5])");
    assert!(owning.eq([1, 3, 5]));
}

#[test]
fn set_algebra_constructs_lazily_and_does_not_scan_unneeded_tails() {
    let comparisons = Cell::new(0);
    let key = |id| CountedKey {
        id,
        comparisons: &comparisons,
    };
    let mut left = DSASet::new();
    let mut right = DSASet::new();
    let empty = DSASet::new();
    for id in 0..128 {
        left.insert(key(2 * id));
        right.insert(key(2 * id + 1));
    }
    left.compact();
    right.compact();
    left.insert(key(1000));
    right.insert(key(1001));

    comparisons.set(0);
    let mut union = left.union(&right);
    assert_eq!(comparisons.get(), 0);
    assert_eq!(union.next().unwrap().id, 0);
    assert!(comparisons.get() <= 3);

    comparisons.set(0);
    assert!(left.is_disjoint(&empty));
    assert!(empty.difference(&left).next().is_none());
    assert_eq!(comparisons.get(), 0);

    assert!(!left.is_disjoint(&left));
    assert!(comparisons.get() <= 3);

    let hit = DSASet::from([key(1000)]);
    let miss = DSASet::from([key(1002)]);
    comparisons.set(0);
    let mut intersection = left.intersection(&hit);
    let mut reverse_intersection = hit.intersection(&left);
    let mut difference = miss.difference(&left);
    assert_eq!(comparisons.get(), 0);
    assert_eq!(intersection.next().unwrap().id, 1000);
    assert_eq!(reverse_intersection.next().unwrap().id, 1000);
    assert_eq!(difference.next().unwrap().id, 1002);
    assert!(comparisons.get() <= 3 * 16);
}
