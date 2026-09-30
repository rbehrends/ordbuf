use std::cell::Cell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use ordbuf::DSAMap;

mod common;

use common::CountedDrop;

#[test]
fn point_updates_match_btree_map() {
    let mut actual = DSAMap::new();
    let mut expected = BTreeMap::new();
    let mut seed = 0x83d2_ea90u64;
    for value in 0..10_000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let key = (seed >> 8) % 128;
        match seed % 20 {
            0..=7 => assert_eq!(actual.insert(key, value), expected.insert(key, value)),
            8..=10 => assert_eq!(actual.remove(&key), expected.remove(&key).is_some()),
            11 => assert_eq!(
                actual.remove_with(&key, |key, value| (*key, *value)),
                expected.remove_entry(&key),
            ),
            12 => {
                let modify = |value: &mut i32| *value += 1;
                assert_eq!(
                    actual.get_mut(&key).map(modify),
                    expected.get_mut(&key).map(modify)
                );
            }
            13 => assert_eq!(actual.get_key_value(&key), expected.get_key_value(&key)),
            14 if value % 7 == 0 => {
                let bound = (seed >> 16) % 128;
                let low = key.min(bound);
                let high = key.max(bound);
                let check_traversal = |actual: &DSAMap<_, _>| {
                    assert_eq!(actual.len(), expected.len());
                    assert_eq!(actual.first_key_value(), expected.first_key_value());
                    assert_eq!(actual.last_key_value(), expected.last_key_value());
                    assert!(actual.iter().eq(expected.iter()));
                    assert!(actual.iter().rev().eq(expected.iter().rev()));
                    assert!(actual.range(low..=high).eq(expected.range(low..=high)));
                };
                check_traversal(&actual);
                actual.compact();
                check_traversal(&actual);
            }
            16 => assert_eq!(actual.remove_first(), expected.pop_first().is_some()),
            17 => assert_eq!(actual.remove_last(), expected.pop_last().is_some()),
            18 => assert_eq!(
                actual.remove_first_with(|&key, &value| (key, value)),
                expected.pop_first(),
            ),
            19 => assert_eq!(
                actual.remove_last_with(|&key, &value| (key, value)),
                expected.pop_last(),
            ),
            _ => assert_eq!(actual.contains_key(&key), expected.contains_key(&key)),
        }
        assert_eq!(actual.len(), expected.len());
        if value % 29 == 0 {
            for key in 0..128 {
                assert_eq!(actual.get(&key), expected.get(&key));
            }
        }
    }
}

#[test]
fn deferred_deletion_does_not_hide_a_reinsertion_or_drop_it() {
    let drops = Cell::new(0);
    let mut map = DSAMap::new();
    let key = "key".to_string();
    let original_key_ptr = key.as_ptr();
    assert!(map.insert(key, CountedDrop(&drops)).is_none());
    map.compact();
    assert!(map.insert("key".into(), CountedDrop(&drops)).is_some());
    assert_eq!(
        map.get_key_value("key").unwrap().0.as_ptr(),
        original_key_ptr
    );
    assert_eq!(drops.get(), 1);

    assert!(map.remove("key"));
    assert!(!map.remove("key"));
    assert!(map.is_empty());
    assert_eq!(drops.get(), 1);
    assert!(map.insert("key".into(), CountedDrop(&drops)).is_none());
    assert!(map.contains_key("key"));
    assert_eq!(map.len(), 1);
    map.compact();
    assert!(map.contains_key("key"));
    assert_eq!(drops.get(), 2);

    assert!(map.insert("staged".into(), CountedDrop(&drops)).is_none());
    assert!(map.remove("staged"));
    assert_eq!(drops.get(), 3);
    map.clear();
    assert_eq!(drops.get(), 4);
    assert!(map.is_empty());
}

#[test]
fn a_panicking_removal_callback_keeps_the_entry_live() {
    let mut map = DSAMap::new();
    map.insert("main".to_string(), 2);
    map.compact();
    map.insert("staged".into(), 3);

    for key in ["main", "staged"] {
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                map.remove_with(key, |_, _| panic!("injected callback panic"));
            }))
            .is_err()
        );
        assert!(map.contains_key(key));
    }
    assert_eq!(
        map.remove_with("absent", |_, _| panic!("called on a miss")),
        None::<()>
    );
    assert_eq!(map.len(), 2);
}

#[test]
fn endpoint_removal_preserves_callback_and_drop_semantics() {
    let main_drops = Cell::new(0);
    let staged_drops = Cell::new(0);
    let mut map = DSAMap::from([(1, CountedDrop(&main_drops))]);
    map.insert(2, CountedDrop(&staged_drops));

    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            map.remove_first_with(|_, _| panic!("injected callback panic"));
        }))
        .is_err()
    );
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            map.remove_last_with(|_, _| panic!("injected callback panic"));
        }))
        .is_err()
    );
    assert!(map.keys().copied().eq([1, 2]));
    assert_eq!(main_drops.get(), 0);
    assert_eq!(staged_drops.get(), 0);

    assert_eq!(
        map.remove_first_with(|&key, value| key + value.0.get()),
        Some(1)
    );
    assert_eq!(
        map.remove_last_with(|&key, value| key + value.0.get()),
        Some(2)
    );
    assert_eq!(main_drops.get(), 0);
    assert_eq!(staged_drops.get(), 1);
    assert!(map.is_empty());
    assert_eq!(
        map.remove_first_with(|_, _| panic!("called on empty map")),
        None::<()>
    );
    assert_eq!(
        map.remove_last_with(|_, _| panic!("called on empty map")),
        None::<()>
    );
    map.compact();
    assert_eq!(main_drops.get(), 1);
}

enum DropBomb<'a> {
    Harmless,
    Armed(&'a Cell<bool>),
}

impl Drop for DropBomb<'_> {
    fn drop(&mut self) {
        if let Self::Armed(armed) = self {
            assert!(!armed.replace(false), "injected destructor panic");
        }
    }
}

#[test]
fn clear_leaves_a_usable_empty_map_when_a_destructor_panics() {
    let armed = Cell::new(true);
    let mut map = DSAMap::from([(1, DropBomb::Armed(&armed)), (3, DropBomb::Harmless)]);
    assert!(map.remove(&1));
    map.insert(2, DropBomb::Harmless);
    assert!(armed.get());

    assert!(catch_unwind(AssertUnwindSafe(|| map.clear())).is_err());
    assert!(!armed.get());
    assert!(map.is_empty());
    assert!(map.iter().next().is_none());
    for key in [1, 2, 3] {
        assert!(!map.contains_key(&key));
    }

    assert!(map.insert(1, DropBomb::Harmless).is_none());
    map.compact();
    assert!(map.keys().copied().eq([1]));
    assert!(map.contains_key(&1));
}

#[test]
fn removing_a_staged_entry_detaches_it_before_its_destructor_panics() {
    let armed = Cell::new(true);
    let mut map = DSAMap::from([(1, DropBomb::Harmless)]);
    map.insert(2, DropBomb::Armed(&armed));
    map.insert(3, DropBomb::Harmless);

    assert!(catch_unwind(AssertUnwindSafe(|| map.remove(&2))).is_err());
    assert!(!armed.get());
    assert!(!map.contains_key(&2));
    assert!(map.keys().copied().eq([1, 3]));

    assert!(map.insert(2, DropBomb::Harmless).is_none());
    assert!(map.keys().copied().eq([1, 2, 3]));
}

fn assert_sorted_and_findable<V>(map: &DSAMap<i32, V>) {
    let mut previous = None;
    for (&key, value) in map {
        assert!(previous.is_none_or(|previous| previous < key));
        assert!(
            map.get(&key)
                .is_some_and(|found| std::ptr::eq(found, value))
        );
        previous = Some(key);
    }
}

#[test]
fn retain_leaves_survivors_sorted_and_findable_when_its_predicate_panics() {
    let mut map = DSAMap::from([(1, 10), (2, 20), (3, 30), (4, 40), (5, 50)]);
    assert!(map.remove(&4));
    map.insert(6, 60);
    let mut visited = Vec::new();

    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            map.retain(|&key, _| {
                visited.push(key);
                assert_ne!(key, 3, "injected predicate panic");
                key != 1
            });
        }))
        .is_err()
    );
    assert_eq!(visited, [1, 2, 3]);
    assert_eq!(map.get(&2), Some(&20));
    assert!(!map.contains_key(&4));
    assert_sorted_and_findable(&map);

    assert_eq!(map.insert(7, 70), None);
    assert_eq!(map.get(&7), Some(&70));
}

#[test]
fn retain_leaves_survivors_sorted_and_findable_when_a_destructor_panics() {
    let armed = Cell::new(true);
    let mut map = DSAMap::from([
        (1, DropBomb::Harmless),
        (2, DropBomb::Harmless),
        (3, DropBomb::Armed(&armed)),
        (4, DropBomb::Harmless),
        (5, DropBomb::Harmless),
    ]);
    assert!(map.remove(&4));
    map.insert(6, DropBomb::Harmless);
    let mut rejected_bomb = false;

    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            map.retain(|&key, _| {
                if key == 3 {
                    rejected_bomb = true;
                }
                !matches!(key, 1 | 3)
            });
        }))
        .is_err()
    );
    assert!(rejected_bomb);
    assert!(!armed.get());
    assert!(map.contains_key(&2));
    assert!(!map.contains_key(&4));
    assert_sorted_and_findable(&map);

    assert!(map.insert(7, DropBomb::Harmless).is_none());
    assert!(map.contains_key(&7));
}

#[test]
fn indexing_panics_on_absent_keys_and_finds_staged_reinsertions() {
    let mut map = DSAMap::from([(String::from("kept"), 1), (String::from("removed"), 2)]);
    assert_eq!(map["kept"], 1);
    assert!(catch_unwind(|| map["missing"]).is_err());

    assert!(map.remove("removed"));
    assert!(catch_unwind(|| map["removed"]).is_err());
    assert_eq!(map.insert("staged".into(), 3), None);
    assert_eq!(map["staged"], 3);
    assert_eq!(map.insert("removed".into(), 4), None);
    assert_eq!(map["removed"], 4);
}

#[test]
fn retain_and_split_off_use_live_entries_in_key_order() {
    let mut map = DSAMap::default();
    map.insert("a".to_string(), 1);
    map.insert("c".into(), 3);
    map.insert("d".into(), 4);
    map.compact();
    assert!(map.remove("c"));
    map.insert("b".into(), 2);

    let mut visited = Vec::new();
    map.retain(|key, value| {
        visited.push(key.clone());
        *value *= 10;
        key != "a"
    });
    assert_eq!(visited, ["a", "b", "d"]);
    map.insert("z".into(), 90);
    let upper = map.split_off("d");
    assert_eq!(map.len(), 1);
    assert_eq!(map["b"], 20);
    assert_eq!(upper.len(), 2);
    assert_eq!(upper["d"], 40);
    assert_eq!(upper["z"], 90);
}
