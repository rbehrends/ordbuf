mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use ordbuf::{DSAMap, map::Entry};

use common::Keyed;

#[test]
fn entry_debug_shows_only_the_current_key_and_value() {
    let mut map = DSAMap::from([(1, "one")]);
    assert_eq!(
        format!("{:?}", map.entry(1)),
        "Occupied(OccupiedEntry { key: 1, value: \"one\" })"
    );
    assert_eq!(
        format!("{:?}", map.entry(2)),
        "Vacant(VacantEntry { key: 2 })"
    );

    struct Hidden;

    let mut map = DSAMap::<_, Hidden>::new();
    let Entry::Vacant(vacant) = map.entry(3) else {
        panic!("expected a vacant entry");
    };
    assert_eq!(format!("{vacant:?}"), "VacantEntry { key: 3 }");
}

#[test]
fn entry_combinators_run_only_the_matching_closures() {
    let mut map = DSAMap::new();
    let entry = map.entry("alpha".to_string()).and_modify(|_| {
        panic!("vacant entry must not run the modifier");
    });
    assert_eq!(entry.key(), "alpha");
    assert_eq!(*entry.or_insert_with_key(|key| key.len()), 5);

    let value = map
        .entry("alpha".into())
        .and_modify(|value| *value += 1)
        .or_insert_with(|| panic!("occupied entry must not build a default"));
    *value += 2;
    assert_eq!(map.get("alpha"), Some(&8));
    assert_eq!(
        *map.entry("alpha".into())
            .or_insert_with_key(|_| panic!("occupied entry must not build a default")),
        8,
    );
    assert_eq!(*map.entry("beta".into()).or_insert_with(|| 3), 3);
    assert_eq!(*map.entry("gamma".into()).or_default(), 0);
    assert_eq!(*map.entry("beta".into()).or_default(), 3);
}

#[test]
fn occupied_handles_edit_values_and_retain_the_stored_key_in_both_buffers() {
    let mut map = DSAMap::new();
    *map.entry(Keyed(1, "stored")).or_insert(0) += 1;
    for start in [1, 4] {
        let entry = map.entry(Keyed(1, "incoming"));
        assert_eq!(entry.key().1, "stored");
        let Entry::Occupied(mut occupied) = entry else {
            panic!("expected a live entry");
        };
        assert_eq!(occupied.key().1, "stored");
        assert_eq!(*occupied.get(), start);
        *occupied.get_mut() += 1;
        assert_eq!(occupied.insert(start + 2), start + 1);
        *occupied.into_mut() += 1;
        assert_eq!(map.get(&Keyed(1, "lookup")), Some(&(start + 3)));
        map.compact();
    }
}

#[test]
fn entry_ignores_a_marked_main_key_and_uses_the_reinserted_representative() {
    let mut map = DSAMap::from([(String::from("key"), 10)]);
    assert!(map.remove("key"));

    let replacement = String::from("key");
    let replacement_ptr = replacement.as_ptr();
    let Entry::Vacant(vacant) = map.entry(replacement) else {
        panic!("a marked key must be vacant");
    };
    assert_eq!(vacant.key().as_ptr(), replacement_ptr);
    *vacant.insert(20) += 1;

    let Entry::Occupied(occupied) = map.entry(String::from("key")) else {
        panic!("a reinserted key must be occupied");
    };
    assert_eq!(occupied.key().as_ptr(), replacement_ptr);
    assert_eq!(*occupied.get(), 21);
}

#[test]
fn vacant_handle_can_return_the_key_without_inserting_it() {
    let mut map = DSAMap::<String, i32>::new();
    let Entry::Vacant(vacant) = map.entry("key".into()) else {
        panic!("expected an absent key");
    };
    assert_eq!(vacant.key(), "key");
    assert_eq!(vacant.into_key(), "key");
    assert!(map.is_empty());
}

#[test]
fn a_panicking_default_factory_leaves_the_entry_vacant() {
    let mut map = DSAMap::from([(1, 10)]);
    let result = catch_unwind(AssertUnwindSafe(|| {
        map.entry(2)
            .or_insert_with(|| panic!("injected factory panic"));
    }));
    assert!(result.is_err());
    assert_eq!(map.get(&1), Some(&10));
    assert!(!map.contains_key(&2));
}
