# ordbuf

This package provides an implementation of an associative container for ordered elements in safe Rust using differential sorted arrays. The main goal is a more memory-efficient representation than tree-based containers, at the cost of some efficiency loss for insertions and deletions.

Basic operations:

* Insertion: Takes amortized $O(\sqrt{n})$ time.
* Deletion: Takes amortized $O(\sqrt{n})$ time.
* Lookup: Takes $O(\log{n})$ time.
* Finding the minimum/maximum element: Takes $O(\log n)$ time.
* Range queries: Take $O(\log{n})$ time to find the endpoints of the range, then $O(\text{len}(\text{range}) + \sqrt{n})$ for iteration.

The container can also be compacted at any time, which takes $O(n)$ time, after which all read-only operations have the same time and space complexity as operations on a sorted array and the space overhead is $O(1)$.

The API aims to implement most of the `BTreeMap`/`BTreeSet` functionality. Operations that delete a value and then return it are the main exception, as they cannot be efficiently supported in safe Rust.

The data structure has a worst-case space overhead of $O(\sqrt{n})$. Insertion and deletion may temporarily require $O(n)$ space to perform compaction. A safe Rust implementation also requires that deletions of container elements be deferred until compaction. This could be avoided by using `MaybeUninit`, but only at the cost of complicating the implementation, especially while keeping lookup time at $O(\log{n})$.

Initialization of the container from arrays, vectors, or iterators is optimized to be faster than repeated insertions. Bulk insertions via `extend()` are also optimized to avoid the per-insertion $O(\sqrt{n})$ overhead, though any compaction triggered still takes $O(n)$ time.

# Example

```rust
use ordbuf::DSAMap;

let mut counts = DSAMap::from([("pear", 1), ("apple", 2)]);
*counts.entry("pear").or_default() += 1;

assert_eq!(counts.get("pear"), Some(&2));
assert!(counts.keys().copied().eq(["apple", "pear"]));
```

# Documentation

Run `cargo doc --no-deps --open` for API details. The API mimics the `std::collections::{BTreeMap,BTreeSet}` interface to the extent possible, so most of the operations should be familiar. The main difference is that operations that remove an item and also return it are not possible, because deletions are deferred and the collection must maintain ownership of the deleted item until compaction. Alternative methods such as `remove_with()` to provide similar functionality via closures are available instead.

## Related work

The algorithm implemented by this container was inspired by the implementation of `precord` objects in GAP. The idea is fairly straightforward and we expect that this data structure or one that is very similar has been implemented independently elsewhere. We therefore do not make any claims regarding novelty of either the concept, design details, or time/space complexity guarantees.

Following design and implementation of the algorithm, a subsequent AI-assisted literature search based on the specification and code identified the following closely related work:

- **Bentley, J. L., and Saxe, J. B. (1980).** [Decomposable Searching Problems I: Static-to-Dynamic Transformation](https://users.ime.usp.br/~cris/aulas/19_1_6957/BentleyS1980-DSP.pdf). *Journal of Algorithms*, 1(4), 301–358.

  The insertion-only functionality of our container closely resembles that of the triangular transform (Section 3.2) described by Bentley and Saxe, with the main difference being the choice of rebuilding thresholds and the fact that the transform is defined for generic data structures specified in terms of abstract building and unbuilding operations. Applying their analysis to sorted arrays built from scratch would result in an amortized insertion complexity of $O(\sqrt n \log n)$. However, they also suggest merging structures as an optimization, which, when applied to sorted arrays, likewise results in amortized time complexity of $O(\sqrt n)$.

  Bentley and Saxe also describe a similar mechanism to ours for deferred deletions by recording deletions in "ghost structures" (Section 6.2). However, they record elements rather than positions, while we exploit the fact that we are using a sorted array that remains unchanged between compactions.

  The main practical difference from our differential sorted arrays is that their construction relies on rebuilding at precise sizes, whereas we merely impose upper bounds on the size of insertion and deletion buffers. This makes our approach more flexible in supporting operations other than single-element insertions, in particular bulk initialization from existing arrays or compaction at arbitrary times, without having to ensure that the required strict size invariants are met.

- **Lamb, A., et al. (2012).** [The Vertica Analytic Database: C-Store 7 Years Later](https://www.vldb.org/pvldb/vol5/p1790_andrewlamb_vldb2012.pdf). *Proceedings of the VLDB Endowment*, 5(12), 1790–1801.

  The Vertica Analytic Database employs separate read- and write-optimized stores and implements deletions by recording them in delete vectors containing storage positions (Sections 3.7–3.7.1). Its mergeout operation (Section 4) merges multiple sorted storage containers and reclaims the space occupied by deleted records. These operations resemble the corresponding mechanisms used by our container, but with different rebuilding policies.

- **Héman, S., Zukowski, M., Nes, N., Sidirourgos, L., and Boncz, P. (2010).** [Positional Update Handling in Column Stores](https://ir.cwi.nl/pub/16172/16172D.pdf). *Proceedings of the 2010 ACM SIGMOD International Conference on Management of Data*.

  The paper introduces the Positional Delta Tree (PDT), a new differential data structure. It is implemented as a B-tree that records insertions, deletions, and modifications of a persistent column store that is expensive to modify directly. These operations, especially deletions and modifications, are recorded with respect to the positions of the rows they affect. As with our container, deletions are executed immediately if they affect staged insertions and deferred otherwise. Also, the PDT updates are periodically merged into the main store (called checkpointing), though the paper does not describe precise criteria for when these checkpoints should occur.

# Notes

This project was developed with AI assistance.
