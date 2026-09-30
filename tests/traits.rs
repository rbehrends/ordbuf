mod common;

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use ordbuf::{DSAMap, DSASet};

use common::Keyed;

struct Tracked<'a> {
    label: &'static str,
    clones: &'a Cell<usize>,
}

impl Clone for Tracked<'_> {
    fn clone(&self) -> Self {
        self.clones.set(self.clones.get() + 1);
        Self {
            label: self.label,
            clones: self.clones,
        }
    }
}

#[test]
fn map_clone_clones_only_live_values_and_can_be_modified_independently() {
    let counts = [const { Cell::new(0) }; 5];
    let value = |index: usize, label| Tracked {
        label,
        clones: &counts[index],
    };
    let mut map = DSAMap::from([
        (1, value(0, "main")),
        (2, value(1, "removed")),
        (4, value(2, "old")),
    ]);
    map.compact();
    assert!(map.remove(&2));
    assert!(map.remove(&4));
    map.insert(3, value(3, "staged"));
    map.insert(4, value(4, "new"));

    let mut cloned = map.clone();
    assert_eq!(counts.each_ref().map(Cell::get), [1, 0, 0, 1, 1]);
    assert!(cloned.iter().map(|(&key, value)| (key, value.label)).eq([
        (1, "main"),
        (3, "staged"),
        (4, "new"),
    ]));
    cloned.get_mut(&4).unwrap().label = "updated";
    assert!(cloned.remove(&1));
    assert_eq!(map.get(&4).unwrap().label, "new");
    assert!(map.contains_key(&1));
}

impl Clone for Keyed<usize, Tracked<'_>> {
    fn clone(&self) -> Self {
        Self(self.0, self.1.clone())
    }
}

#[test]
fn set_clone_clones_live_representatives_not_marked_ones() {
    let counts = [const { Cell::new(0) }; 3];
    let key = |id: usize, index: usize, label| {
        Keyed(
            id,
            Tracked {
                label,
                clones: &counts[index],
            },
        )
    };
    let mut set = DSASet::from([key(1, 0, "main"), key(2, 1, "old")]);
    set.compact();
    assert!(set.remove(&2));
    assert!(set.insert(key(2, 2, "new")));

    let mut cloned = set.clone();
    assert_eq!(counts.each_ref().map(Cell::get), [1, 0, 1]);
    assert!(
        cloned
            .iter()
            .map(|key| (key.0, key.1.label))
            .eq([(1, "main"), (2, "new")])
    );
    assert!(cloned.remove(&1));
    assert!(set.contains(&1));
}

#[test]
fn debug_formats_only_live_contents_in_order_like_btree_collections() {
    let mut map = DSAMap::from([(2, "old"), (4, "main"), (5, "removed")]);
    map.compact();
    assert!(map.remove(&2));
    assert!(map.remove(&5));
    map.extend([(2, "new"), (3, "staged")]);
    let expected_map = BTreeMap::from([(2, "new"), (3, "staged"), (4, "main")]);
    assert_eq!(format!("{map:?}"), format!("{expected_map:?}"));
    assert_eq!(format!("{map:#?}"), format!("{expected_map:#?}"));

    let mut set = DSASet::from([2, 4, 5]);
    set.compact();
    assert!(set.remove(&2));
    assert!(set.remove(&5));
    set.extend([2, 3]);
    let expected_set = BTreeSet::from([2, 3, 4]);
    assert_eq!(format!("{set:?}"), format!("{expected_set:?}"));
    assert_eq!(format!("{set:#?}"), format!("{expected_set:#?}"));
}

fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[test]
fn map_equality_and_hash_ignore_staging_and_work_for_hash_map_keys() {
    let mut buffered = DSAMap::from([(1, "one"), (2, "old"), (5, "removed")]);
    buffered.compact();
    assert!(buffered.remove(&2));
    assert!(buffered.remove(&5));
    buffered.extend([(2, "new"), (4, "four")]);

    let mut dense = DSAMap::from([(4, "four"), (1, "one"), (2, "new")]);
    dense.compact();
    assert_eq!(buffered, dense);
    assert_eq!(hash_of(&buffered), hash_of(&dense));
    assert_ne!(dense, DSAMap::from([(1, "one"), (2, "old"), (4, "four")]));
    assert_ne!(dense, DSAMap::from([(1, "one"), (2, "new")]));

    let index = HashMap::from([(buffered, "found")]);
    assert_eq!(index.get(&dense), Some(&"found"));
}

#[test]
fn set_equality_and_hash_ignore_staging_and_deduplicate_hash_set_keys() {
    let mut buffered = DSASet::from([1, 3, 7]);
    buffered.compact();
    assert!(buffered.remove(&3));
    assert!(buffered.remove(&7));
    buffered.extend([3, 4]);

    let mut dense = DSASet::from([4, 3, 1]);
    dense.compact();
    assert_eq!(buffered, dense);
    assert_eq!(hash_of(&buffered), hash_of(&dense));
    assert_ne!(dense, DSASet::from([1, 3, 7]));

    let mut keys = HashSet::from([buffered]);
    assert!(!keys.insert(dense));
    assert_eq!(keys.len(), 1);
}

#[test]
fn map_equality_supports_values_that_are_only_partially_equal() {
    assert_eq!(DSAMap::from([(1, 1.5)]), DSAMap::from([(1, 1.5)]));
    let nan = DSAMap::from([(1, f64::NAN)]);
    assert_ne!(nan, nan.clone());
}

#[test]
fn map_ordering_matches_btree_over_live_key_value_pairs() {
    let mut map = DSAMap::from([(1, 10), (2, 0), (4, 40), (8, 80)]);
    map.compact();
    assert!(map.remove(&2));
    assert!(map.remove(&8));
    map.insert(2, 20);
    let expected = BTreeMap::from([(1, 10), (2, 20), (4, 40)]);

    let cases: &[&[(i32, i32)]] = &[
        &[(2, 0)],
        &[(1, 11)],
        &[(1, 10), (2, 20)],
        &[(1, 10), (2, 20), (4, 40), (6, 60)],
        &[(4, 40), (2, 20), (1, 10)],
    ];
    for &entries in cases {
        let mut other: DSAMap<_, _> = entries.iter().copied().collect();
        other.compact();
        let expected_other: BTreeMap<_, _> = entries.iter().copied().collect();
        let order = expected.cmp(&expected_other);
        assert_eq!(map.cmp(&other), order);
        assert_eq!(map.partial_cmp(&other), Some(order));
        assert_eq!(map == other, order.is_eq());
    }
}

#[test]
fn map_partial_ordering_propagates_incomparable_values_when_needed() {
    let nan = DSAMap::from([(1, f64::NAN)]);
    let same_key = DSAMap::from([(1, 0.0)]);
    let later_key = DSAMap::from([(2, 0.0)]);
    assert_eq!(nan.partial_cmp(&same_key), None);
    assert_eq!(nan.partial_cmp(&later_key), Some(Ordering::Less));
}

#[test]
fn set_ordering_matches_btree_over_live_values() {
    let mut set = DSASet::from([1, 4, 7]);
    set.compact();
    assert!(set.remove(&7));
    set.insert(2);
    let expected = BTreeSet::from([1, 2, 4]);

    let cases: &[&[i32]] = &[&[2], &[1, 2], &[1, 2, 4, 5], &[4, 2, 1]];
    for &values in cases {
        let mut other: DSASet<_> = values.iter().copied().collect();
        other.compact();
        let expected_other: BTreeSet<_> = values.iter().copied().collect();
        let order = expected.cmp(&expected_other);
        assert_eq!(set.cmp(&other), order);
        assert_eq!(set.partial_cmp(&other), Some(order));
        assert_eq!(set == other, order.is_eq());
    }
}
