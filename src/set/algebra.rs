use std::cmp::Ordering;
use std::fmt::Debug;
use std::iter::FusedIterator;

use super::{DSASet, Iter};
use crate::storage::iter::{clone_iterator, debug_iterator};

// Unlike `std::iter::Peekable`, this wrapper stores `Iter` without requiring `T: Ord`.
struct Lookahead<'a, T> {
    iter: Iter<'a, T>,
    peeked: Option<&'a T>,
}

clone_iterator!([T] Lookahead<'_, T>, iter, peeked);

impl<'a, T: Ord> Lookahead<'a, T> {
    fn new(iter: Iter<'a, T>) -> Self {
        Self { iter, peeked: None }
    }

    fn peek(&mut self) -> Option<&'a T> {
        if self.peeked.is_none() {
            self.peeked = self.iter.next();
        }
        self.peeked
    }

    fn next(&mut self) -> Option<&'a T> {
        self.peeked.take().or_else(|| self.iter.next())
    }

    fn is_empty(&self) -> bool {
        self.peeked.is_none() && self.iter.len() == 0
    }
}

struct Merge<'a, T> {
    left: Lookahead<'a, T>,
    right: Lookahead<'a, T>,
}

clone_iterator!([T] Merge<'_, T>, left, right);

enum Event<'a, T> {
    Left(&'a T),
    Right(&'a T),
    Both(&'a T),
}

impl<'a, T: Ord> Merge<'a, T> {
    fn new(left: &'a DSASet<T>, right: &'a DSASet<T>) -> Self {
        Self {
            left: Lookahead::new(left.iter()),
            right: Lookahead::new(right.iter()),
        }
    }
}

impl<'a, T: Ord> Iterator for Merge<'a, T> {
    type Item = Event<'a, T>;

    fn next(&mut self) -> Option<Self::Item> {
        match (self.left.peek(), self.right.peek()) {
            (Some(left), Some(right)) => match left.cmp(right) {
                Ordering::Less => self.left.next().map(Event::Left),
                Ordering::Greater => self.right.next().map(Event::Right),
                Ordering::Equal => {
                    self.right.next();
                    self.left.next().map(Event::Both)
                }
            },
            (Some(_), None) => self.left.next().map(Event::Left),
            (None, Some(_)) => self.right.next().map(Event::Right),
            (None, None) => None,
        }
    }
}

enum TraversalState<'a, T> {
    Merge(Merge<'a, T>),
    Singleton {
        singleton: &'a DSASet<T>,
        other: &'a DSASet<T>,
        singleton_is_left: bool,
    },
    Done,
}

impl<T> Clone for TraversalState<'_, T> {
    fn clone(&self) -> Self {
        match *self {
            Self::Merge(ref merge) => Self::Merge(merge.clone()),
            Self::Singleton {
                singleton,
                other,
                singleton_is_left,
            } => Self::Singleton {
                singleton,
                other,
                singleton_is_left,
            },
            Self::Done => Self::Done,
        }
    }
}

/// A lazy iterator over values in the first set but not the second, in order.
pub struct Difference<'a, T> {
    traversal: TraversalState<'a, T>,
}

clone_iterator!([T] Difference<'_, T>, traversal);
debug_iterator!([T: Ord + Debug] Difference<'_, T>);

impl<'a, T: Ord> Iterator for Difference<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.traversal {
            TraversalState::Merge(merge) => {
                while !merge.left.is_empty() {
                    if let Event::Left(value) = merge.next()? {
                        return Some(value);
                    }
                }
                None
            }
            TraversalState::Singleton {
                singleton, other, ..
            } => {
                let result = singleton.first().filter(|&value| !other.contains(value));
                self.traversal = TraversalState::Done;
                result
            }
            TraversalState::Done => None,
        }
    }
}

impl<T: Ord> FusedIterator for Difference<'_, T> {}

/// A lazy iterator over values present in both sets, in order.
///
/// Equal values are yielded from the first set.
pub struct Intersection<'a, T> {
    traversal: TraversalState<'a, T>,
}

clone_iterator!([T] Intersection<'_, T>, traversal);
debug_iterator!([T: Ord + Debug] Intersection<'_, T>);

impl<'a, T: Ord> Iterator for Intersection<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.traversal {
            TraversalState::Merge(merge) => {
                while !merge.left.is_empty() && !merge.right.is_empty() {
                    if let Event::Both(value) = merge.next()? {
                        return Some(value);
                    }
                }
                None
            }
            TraversalState::Singleton {
                singleton,
                other,
                singleton_is_left,
            } => {
                let candidate = singleton.first();
                let result = if *singleton_is_left {
                    candidate.filter(|&value| other.contains(value))
                } else {
                    candidate.and_then(|value| other.get(value))
                };
                self.traversal = TraversalState::Done;
                result
            }
            TraversalState::Done => None,
        }
    }
}

impl<T: Ord> FusedIterator for Intersection<'_, T> {}

/// A lazy iterator over values present in exactly one of the two sets, in order.
pub struct SymmetricDifference<'a, T> {
    merge: Merge<'a, T>,
}

clone_iterator!([T] SymmetricDifference<'_, T>, merge);
debug_iterator!([T: Ord + Debug] SymmetricDifference<'_, T>);

impl<'a, T: Ord> Iterator for SymmetricDifference<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.merge.find_map(|event| match event {
            Event::Left(value) | Event::Right(value) => Some(value),
            Event::Both(_) => None,
        })
    }
}

impl<T: Ord> FusedIterator for SymmetricDifference<'_, T> {}

/// A lazy iterator over values present in either set, in order, without duplicates.
///
/// Equal values are yielded from the first set.
pub struct Union<'a, T> {
    merge: Merge<'a, T>,
}

clone_iterator!([T] Union<'_, T>, merge);
debug_iterator!([T: Ord + Debug] Union<'_, T>);

impl<'a, T: Ord> Iterator for Union<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.merge.next().map(|event| match event {
            Event::Left(value) | Event::Right(value) | Event::Both(value) => value,
        })
    }
}

impl<T: Ord> FusedIterator for Union<'_, T> {}

impl<T: Ord> DSASet<T> {
    /// Visits the values in `self` but not in `other`, in order.
    pub fn difference<'a>(&'a self, other: &'a Self) -> Difference<'a, T> {
        let traversal = match self.len() {
            0 => TraversalState::Done,
            1 if !other.is_empty() => TraversalState::Singleton {
                singleton: self,
                other,
                singleton_is_left: true,
            },
            _ => TraversalState::Merge(Merge::new(self, other)),
        };
        Difference { traversal }
    }

    /// Visits the values present in both sets, in order.
    ///
    /// When both sets contain an equal value, the iterator yields the one stored in `self`.
    pub fn intersection<'a>(&'a self, other: &'a Self) -> Intersection<'a, T> {
        let traversal = match (self.len(), other.len()) {
            (0, _) | (_, 0) => TraversalState::Done,
            (1, _) => TraversalState::Singleton {
                singleton: self,
                other,
                singleton_is_left: true,
            },
            (_, 1) => TraversalState::Singleton {
                singleton: other,
                other: self,
                singleton_is_left: false,
            },
            _ => TraversalState::Merge(Merge::new(self, other)),
        };
        Intersection { traversal }
    }

    /// Visits the values present in exactly one of the two sets, in order.
    pub fn symmetric_difference<'a>(&'a self, other: &'a Self) -> SymmetricDifference<'a, T> {
        SymmetricDifference {
            merge: Merge::new(self, other),
        }
    }

    /// Visits the values present in either set, in order, without duplicates.
    ///
    /// When both sets contain an equal value, the iterator yields the one stored in `self`.
    pub fn union<'a>(&'a self, other: &'a Self) -> Union<'a, T> {
        Union {
            merge: Merge::new(self, other),
        }
    }

    /// Returns whether the sets have no values in common.
    pub fn is_disjoint(&self, other: &Self) -> bool {
        self.intersection(other).next().is_none()
    }

    /// Returns whether every value in `self` is also in `other`.
    pub fn is_subset(&self, other: &Self) -> bool {
        self.len() <= other.len() && self.difference(other).next().is_none()
    }

    /// Returns whether every value in `other` is also in `self`.
    pub fn is_superset(&self, other: &Self) -> bool {
        other.is_subset(self)
    }
}
