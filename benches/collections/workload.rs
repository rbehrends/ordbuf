use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::time::{Duration, Instant};

use ordbuf::{DSAMap, DSASet};

const READ_OPS_PER_SAMPLE: usize = 65_536;

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Build,
    Lookup,
    Scan,
    Churn,
}

impl Operation {
    pub(super) const ALL: [Self; 4] = [Self::Build, Self::Lookup, Self::Scan, Self::Churn];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Lookup => "lookup",
            Self::Scan => "scan",
            Self::Churn => "churn",
        }
    }

    fn ops_per_pass(self, size: usize) -> usize {
        match self {
            Self::Build | Self::Scan => size,
            Self::Lookup | Self::Churn => 2 * size,
        }
    }
}

pub(super) fn integer_key(counter: u64) -> u64 {
    // SplitMix64's mixer permutes the counters so insertions are not in key order.
    let x = counter.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub(super) fn string_key(counter: u64) -> String {
    format!("{:x}", md5::compute(counter.to_le_bytes()))
}

pub(super) struct Dataset<K> {
    keys: Vec<K>,
    size: usize,
}

impl<K> Dataset<K> {
    pub(super) fn new(size: usize, make_key: impl Fn(u64) -> K) -> Self {
        Self {
            keys: (0..2 * size as u64).map(make_key).collect(),
            size,
        }
    }

    fn resident(&self) -> &[K] {
        &self.keys[..self.size]
    }

    fn extra(&self) -> &[K] {
        &self.keys[self.size..]
    }
}

pub(super) trait Collection<K>: Sized {
    fn new() -> Self;
    fn insert_key(&mut self, key: K);
    fn contains(&self, key: &K) -> bool;
    fn remove_key(&mut self, key: &K) -> bool;
    fn len(&self) -> usize;
    fn scan(&self) -> usize;
}

fn visit(items: impl Iterator) -> usize {
    items.fold(0, |count, item| {
        black_box(item);
        count + 1
    })
}

macro_rules! map_adapter {
    ($map:ident, $removed:expr) => {
        impl<K: Ord> Collection<K> for $map<K, u64> {
            fn new() -> Self {
                $map::new()
            }

            fn insert_key(&mut self, key: K) {
                self.insert(key, 1);
            }

            fn contains(&self, key: &K) -> bool {
                self.get(key).is_some()
            }

            fn remove_key(&mut self, key: &K) -> bool {
                ($removed)(self.remove(key))
            }

            fn len(&self) -> usize {
                $map::len(self)
            }

            fn scan(&self) -> usize {
                visit(self.iter())
            }
        }
    };
}

map_adapter!(DSAMap, std::convert::identity);
map_adapter!(BTreeMap, |value: Option<u64>| value.is_some());

macro_rules! set_adapter {
    ($set:ident) => {
        impl<K: Ord> Collection<K> for $set<K> {
            fn new() -> Self {
                $set::new()
            }

            fn insert_key(&mut self, key: K) {
                self.insert(key);
            }

            fn contains(&self, key: &K) -> bool {
                $set::contains(self, key)
            }

            fn remove_key(&mut self, key: &K) -> bool {
                self.remove(key)
            }

            fn len(&self) -> usize {
                $set::len(self)
            }

            fn scan(&self) -> usize {
                visit(self.iter())
            }
        }
    };
}

set_adapter!(DSASet);
set_adapter!(BTreeSet);

enum PreparedOperation<C> {
    Build,
    Lookup(C),
    Scan(C),
    Churn,
}

pub(super) struct Workload<'a, K, C> {
    dataset: &'a Dataset<K>,
    operation: PreparedOperation<C>,
    passes: usize,
    ops_per_pass: usize,
}

impl<'a, K: Ord + Clone, C: Collection<K>> Workload<'a, K, C> {
    pub(super) fn new(dataset: &'a Dataset<K>, operation: Operation) -> Self {
        let ops_per_pass = operation.ops_per_pass(dataset.size);
        let passes = match operation {
            Operation::Lookup | Operation::Scan => READ_OPS_PER_SAMPLE.div_ceil(ops_per_pass),
            Operation::Build | Operation::Churn => 1,
        };
        let operation = match operation {
            Operation::Build => PreparedOperation::Build,
            Operation::Lookup => PreparedOperation::Lookup(populate(dataset.resident())),
            Operation::Scan => PreparedOperation::Scan(populate(dataset.resident())),
            Operation::Churn => PreparedOperation::Churn,
        };
        Self {
            dataset,
            operation,
            passes,
            ops_per_pass,
        }
    }

    pub(super) fn operations(&self) -> usize {
        self.passes * self.ops_per_pass
    }

    pub(super) fn sample(&self) -> Duration {
        match &self.operation {
            PreparedOperation::Build => self.build(),
            PreparedOperation::Lookup(collection) => self.lookup(collection),
            PreparedOperation::Scan(collection) => self.scan(collection),
            PreparedOperation::Churn => self.churn(),
        }
    }

    fn build(&self) -> Duration {
        let mut keys = self.dataset.resident().to_vec();
        let start = Instant::now();
        let mut collection = C::new();
        for key in keys.drain(..) {
            collection.insert_key(key);
        }
        black_box(&collection);
        let elapsed = start.elapsed();
        assert_eq!(collection.len(), self.dataset.size);
        elapsed
    }

    fn lookup(&self, collection: &C) -> Duration {
        let start = Instant::now();
        let mut hits = 0;
        for _ in 0..self.passes {
            for (hit, miss) in self
                .dataset
                .resident()
                .iter()
                .rev()
                .zip(self.dataset.extra())
            {
                hits += usize::from(collection.contains(black_box(hit)));
                hits += usize::from(collection.contains(black_box(miss)));
            }
        }
        black_box(hits);
        let elapsed = start.elapsed();
        assert_eq!(hits, self.passes * self.dataset.size);
        elapsed
    }

    fn scan(&self, collection: &C) -> Duration {
        let start = Instant::now();
        let mut count = 0;
        for _ in 0..self.passes {
            count += black_box(collection).scan();
        }
        black_box(count);
        let elapsed = start.elapsed();
        assert_eq!(count, self.operations());
        elapsed
    }

    fn churn(&self) -> Duration {
        let mut collection: C = populate(self.dataset.resident());
        let mut replacements = self.dataset.extra().to_vec();
        let start = Instant::now();
        let mut removed = 0;
        for (old, new) in self
            .dataset
            .resident()
            .iter()
            .rev()
            .zip(replacements.drain(..))
        {
            removed += usize::from(collection.remove_key(black_box(old)));
            collection.insert_key(new);
        }
        black_box(removed);
        black_box(&collection);
        let elapsed = start.elapsed();
        assert_eq!(removed, self.dataset.size);
        assert_eq!(collection.len(), self.dataset.size);
        elapsed
    }
}

fn populate<K: Ord + Clone, C: Collection<K>>(keys: &[K]) -> C {
    let mut collection = C::new();
    for key in keys.iter().cloned() {
        collection.insert_key(key);
    }
    assert_eq!(collection.len(), keys.len());
    collection
}
