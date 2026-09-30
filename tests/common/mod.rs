#![allow(
    dead_code,
    reason = "each test target uses a different subset of fixtures"
)]

use std::borrow::Borrow;
use std::cell::Cell;
use std::cmp::Ordering;

/// The payload distinguishes representatives without affecting key comparisons.
pub struct Keyed<K, P>(pub K, pub P);

impl<K, P> Borrow<K> for Keyed<K, P> {
    fn borrow(&self) -> &K {
        &self.0
    }
}

impl<K: PartialEq, P> PartialEq for Keyed<K, P> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<K: Eq, P> Eq for Keyed<K, P> {}

impl<K: Ord, P> PartialOrd for Keyed<K, P> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<K: Ord, P> Ord for Keyed<K, P> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

pub struct CountedKey<'a> {
    pub id: usize,
    pub comparisons: &'a Cell<usize>,
}

impl PartialEq for CountedKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for CountedKey<'_> {}

impl PartialOrd for CountedKey<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CountedKey<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.comparisons.set(self.comparisons.get() + 1);
        self.id.cmp(&other.id)
    }
}

pub struct CountedDrop<'a>(pub &'a Cell<usize>);

impl Drop for CountedDrop<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

pub struct PanicOnDrop(pub bool);

impl Drop for PanicOnDrop {
    fn drop(&mut self) {
        assert!(!self.0, "injected destructor panic");
    }
}

#[derive(Clone, Copy)]
pub enum KeyState {
    Absent,
    LiveMain,
    MarkedMain,
    Staged,
    Reinserted,
}

impl KeyState {
    const ALL: [Self; 5] = [
        Self::Absent,
        Self::LiveMain,
        Self::MarkedMain,
        Self::Staged,
        Self::Reinserted,
    ];

    pub fn in_main(self) -> bool {
        matches!(self, Self::LiveMain | Self::MarkedMain | Self::Reinserted)
    }

    pub fn has_deletion(self) -> bool {
        matches!(self, Self::MarkedMain | Self::Reinserted)
    }

    pub fn in_staging(self) -> bool {
        matches!(self, Self::Staged | Self::Reinserted)
    }
}

/// Enumerates all assignments of buffer states to `N` keys.
pub fn key_states<const N: usize>() -> impl Iterator<Item = [KeyState; N]> {
    let base = KeyState::ALL.len();
    (0..base.pow(N as u32)).map(move |mut state| {
        std::array::from_fn(|_| {
            let kind = KeyState::ALL[state % base];
            state /= base;
            kind
        })
    })
}
