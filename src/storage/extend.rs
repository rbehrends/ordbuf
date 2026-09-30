//! Batch extension into the sorted insertion buffer, with at most one compaction.

use std::cmp::Ordering;
use std::mem;

use super::compact::{MergePlan, PreparedMerge, merge_into_empty_main, trim_staging_capacity};
use super::{DifferentialSortedArray, MIN_BUF_SIZE, sort_dedup, staging_len_at_limit};

/// A single action when merging staged insertions with a sorted incoming batch.
///
/// Each step consumes the next pair from one or both inputs, while only the
/// first three variants emit a pair into the merged staging run.
enum Step {
    KeepStaged,
    ReplaceStaged,
    Insert,
    ReplaceMain(usize),
}

struct BatchPlan {
    steps: Vec<Step>,
    new_keys: usize,
}

impl BatchPlan {
    fn build<K: Ord, V>(data: &DifferentialSortedArray<K, V>, batch: &[(K, V)]) -> Self {
        let mut steps = Vec::with_capacity(batch.len());
        let mut staged = data.insertions.iter().peekable();
        let mut new_keys = 0;
        for (key, _) in batch {
            if let Some(positions) = data.find_live_main(key) {
                steps.push(Step::ReplaceMain(positions.main_index));
                continue;
            }
            let step = loop {
                match staged.peek().map(|(stored, _)| stored.cmp(key)) {
                    Some(Ordering::Less) => {
                        staged.next();
                        steps.push(Step::KeepStaged);
                    }
                    Some(Ordering::Equal) => {
                        staged.next();
                        break Step::ReplaceStaged;
                    }
                    _ => {
                        new_keys += 1;
                        break Step::Insert;
                    }
                }
            };
            steps.push(step);
        }
        steps.extend(staged.map(|_| Step::KeepStaged));
        Self { steps, new_keys }
    }

    /// Peeks at the merged staging run so compaction can be planned before moving any entries.
    fn staged_keys<'a, K, V>(
        &'a self,
        staged: &'a [(K, V)],
        batch: &'a [(K, V)],
    ) -> impl Iterator<Item = &'a K> {
        let mut staged = staged.iter();
        let mut batch = batch.iter();
        self.steps.iter().filter_map(move |step| {
            match step {
                Step::KeepStaged => staged.next(),
                Step::ReplaceStaged => {
                    batch.next();
                    staged.next()
                }
                Step::Insert => batch.next(),
                Step::ReplaceMain(_) => {
                    batch.next();
                    None
                }
            }
            .map(|(key, _)| key)
        })
    }
}

impl<K: Ord, V> DifferentialSortedArray<K, V> {
    pub(crate) fn extend_pairs(&mut self, iter: impl Iterator<Item = (K, V)>) {
        // Keep unknown-size iterators streaming because they may be unbounded.
        let (lower, upper) = iter.size_hint();
        if upper == Some(lower)
            && lower >= MIN_BUF_SIZE
            && staging_len_at_limit(self.insertions.len().saturating_add(lower), self.main.len())
        {
            self.extend_batch(iter.collect());
        } else {
            for pair in iter {
                self.insert_with(pair, |stored, (_, value)| {
                    mem::replace(&mut stored.1, value)
                });
            }
        }
    }

    fn extend_batch(&mut self, mut batch: Vec<(K, V)>) {
        enum Commit<K, V> {
            KeepStaged,
            AdoptIntoMain,
            ApplyMerge(PreparedMerge<K, V>),
        }

        sort_dedup(&mut batch);
        if self.main.is_empty()
            && self.insertions.is_empty()
            && staging_len_at_limit(batch.len(), 0)
        {
            merge_into_empty_main(&mut self.main, &mut batch);
            trim_staging_capacity(&mut self.insertions, self.main.len());
            trim_staging_capacity(&mut self.deletions, self.main.len());
            return;
        }
        let plan = BatchPlan::build(self, &batch);
        let staged_len = self
            .insertions
            .len()
            .checked_add(plan.new_keys)
            .expect("collection length overflow");

        let compact = plan.new_keys != 0
            && (staging_len_at_limit(staged_len, self.main.len()) || self.staging_at_limit());
        // Plan comparisons against the future staged run so a comparison panic
        // leaves the stored entries untouched.
        let commit = if !compact {
            Commit::KeepStaged
        } else if self.main.is_empty() {
            Commit::AdoptIntoMain
        } else {
            let keys = plan.staged_keys(&self.insertions, &batch);
            Commit::ApplyMerge(
                MergePlan::build(&self.main, &self.deletions, keys, staged_len)
                    .prepare(self.deletions.len()),
            )
        };
        let mut merged = Vec::with_capacity(staged_len);
        let mut discarded = Vec::with_capacity(batch.len() - plan.new_keys);

        // Neither key comparisons nor drops occur until the new staging buffer
        // or the compacted `main` buffer is installed, so an oversized staging
        // buffer never becomes visible in `self`.
        let mut staged = self.insertions.drain(..);
        let mut batch = batch.into_iter();
        for step in plan.steps {
            match step {
                Step::KeepStaged => merged.push(staged.next().expect("planned staged entry")),
                Step::ReplaceStaged => {
                    let mut stored = staged.next().expect("planned staged entry");
                    let mut incoming = batch.next().expect("planned batch entry");
                    mem::swap(&mut stored.1, &mut incoming.1);
                    merged.push(stored);
                    discarded.push(incoming);
                }
                Step::Insert => merged.push(batch.next().expect("planned batch entry")),
                Step::ReplaceMain(index) => {
                    let mut incoming = batch.next().expect("planned batch entry");
                    mem::swap(&mut self.main[index].1, &mut incoming.1);
                    discarded.push(incoming);
                }
            }
        }
        debug_assert!(staged.len() == 0 && batch.len() == 0);
        drop(staged);
        let deleted = match commit {
            Commit::KeepStaged => {
                self.insertions = merged;
                Vec::new()
            }
            Commit::AdoptIntoMain => {
                merge_into_empty_main(&mut self.main, &mut merged);
                trim_staging_capacity(&mut self.insertions, self.main.len());
                trim_staging_capacity(&mut self.deletions, self.main.len());
                Vec::new()
            }
            Commit::ApplyMerge(merge) => {
                let deleted = merge.apply(&mut self.main, merged.into_iter(), &mut self.deletions);
                trim_staging_capacity(&mut self.insertions, self.main.len());
                trim_staging_capacity(&mut self.deletions, self.main.len());
                deleted
            }
        };
        drop(deleted);
        drop(discarded);
    }
}
