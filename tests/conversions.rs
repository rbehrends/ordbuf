mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use ordbuf::{DSAMap, DSASet};

use common::Keyed;

struct Value(&'static str);

#[test]
fn map_conversions_keep_the_first_key_and_last_value() {
    let entries = || {
        [
            (Keyed(2, "first"), Value("old")),
            (Keyed(1, "other"), Value("other")),
            (Keyed(2, "duplicate"), Value("intermediate")),
            (Keyed(2, "last"), Value("new")),
        ]
    };
    let from_vec: DSAMap<_, _> = Vec::from(entries()).into();
    let collected = entries().into_iter().collect();
    for map in [DSAMap::from(entries()), from_vec, collected] {
        assert_eq!(map.keys().map(|key| key.0).collect::<Vec<_>>(), [1, 2]);
        let (key, value) = map.get_key_value(&2).unwrap();
        assert_eq!(key.1, "first");
        assert_eq!(value.0, "new");
    }
}

#[test]
fn set_conversions_keep_the_first_representative() {
    let values = || [Keyed(2, "first"), Keyed(1, "other"), Keyed(2, "duplicate")];
    let from_vec: DSASet<_> = Vec::from(values()).into();
    let collected = values().into_iter().collect();
    for set in [DSASet::from(values()), from_vec, collected] {
        assert_eq!(set.iter().map(|key| key.0).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(set.get(&2).unwrap().1, "first");
    }
}

#[test]
fn map_from_vec_reuses_the_input_allocation() {
    let entries = vec![(3, "three"), (1, "one"), (2, "two")];
    let first_slot = std::ptr::from_ref(&entries[0].0);

    let map = DSAMap::from(entries);
    let (key, value) = map.first_key_value().unwrap();
    assert_eq!((*key, *value), (1, "one"));
    assert!(std::ptr::eq(first_slot, key));
}

#[test]
fn collect_consumes_items_from_other_collections() {
    let source = BTreeMap::from([(3, Value("three")), (1, Value("one"))]);
    let map: DSAMap<_, _> = source.into_iter().collect();
    assert_eq!(
        map.values().map(|v| v.0).collect::<Vec<_>>(),
        ["one", "three"]
    );

    let source = BTreeSet::from([Keyed(3, "three"), Keyed(1, "one")]);
    let set: DSASet<_> = source.into_iter().collect();
    assert_eq!(
        set.iter().map(|v| v.1).collect::<Vec<_>>(),
        ["one", "three"]
    );
}

#[test]
fn extend_uses_the_same_rules_for_existing_entries() {
    let mut map = DSAMap::from([(Keyed(2, "stored"), Value("old"))]);
    map.compact();
    map.extend([
        (Keyed(2, "duplicate"), Value("new")),
        (Keyed(1, "other"), Value("other")),
    ]);
    let (key, value) = map.get_key_value(&2).unwrap();
    assert_eq!(key.1, "stored");
    assert_eq!(value.0, "new");
    assert_eq!(map.len(), 2);

    let mut set = DSASet::from([Keyed(2, "stored")]);
    set.compact();
    set.extend([Keyed(2, "duplicate"), Keyed(1, "other")]);
    assert_eq!(set.get(&2).unwrap().1, "stored");
    assert_eq!(set.len(), 2);
}

#[test]
fn batch_extend_keeps_live_representatives_and_reinserts_marked_keys() {
    let mut map = DSAMap::from([
        (Keyed(0, "main"), Value("old")),
        (Keyed(3, "marked"), Value("old")),
    ]);
    let mut set = DSASet::from([Keyed(0, "main"), Keyed(3, "marked")]);
    assert!(map.remove(&3));
    assert!(set.remove(&3));
    map.insert(Keyed(5, "staged"), Value("old"));
    set.insert(Keyed(5, "staged"));

    let entries = || {
        [
            (Keyed(7, "first new"), Value("early")),
            (Keyed(0, "main duplicate"), Value("early")),
            (Keyed(5, "staged duplicate"), Value("early")),
            (Keyed(3, "reinserted"), Value("early")),
            (Keyed(7, "new duplicate"), Value("new 7")),
            (Keyed(0, "main duplicate"), Value("new 0")),
            (Keyed(5, "staged duplicate"), Value("new 5")),
            (Keyed(3, "reinsertion duplicate"), Value("new 3")),
        ]
    };
    map.extend(entries());
    set.extend(entries().into_iter().map(|(key, _)| key));
    assert!(map.iter().map(|(key, value)| (key.0, key.1, value.0)).eq([
        (0, "main", "new 0"),
        (3, "reinserted", "new 3"),
        (5, "staged", "new 5"),
        (7, "first new", "new 7"),
    ]));
    assert!(set.iter().map(|key| (key.0, key.1)).eq([
        (0, "main"),
        (3, "reinserted"),
        (5, "staged"),
        (7, "first new"),
    ]));
}

#[test]
fn extend_buffers_known_batches_but_streams_unknown_sizes() {
    let input = || {
        (0..16).inspect(|&id| {
            assert_ne!(id, 3, "injected iterator panic");
        })
    };
    let mut set = DSASet::from([-1]);
    assert!(catch_unwind(AssertUnwindSafe(|| set.extend(input()))).is_err());
    assert!(set.iter().copied().eq([-1]));

    assert!(catch_unwind(AssertUnwindSafe(|| set.extend(input().filter(|_| true)))).is_err());
    assert!(set.iter().copied().eq([-1, 0, 1, 2]));
}

#[test]
fn empty_collections_can_be_constructed_in_const_contexts() {
    const MAP: DSAMap<Value, Value> = DSAMap::new();
    const SET: DSASet<Value> = DSASet::new();

    assert!(MAP.is_empty());
    assert!(SET.is_empty());
}

#[test]
fn empty_vectors_and_arrays_convert() {
    assert!(DSAMap::<i32, Value>::from(Vec::new()).is_empty());
    assert!(DSAMap::<i32, Value>::from([]).is_empty());
    assert!(DSASet::<Keyed<i32, &'static str>>::from(Vec::new()).is_empty());
    assert!(DSASet::<Keyed<i32, &'static str>>::from([]).is_empty());
}
