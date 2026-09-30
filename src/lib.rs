//! Ordered collections backed by a sorted main buffer and staged updates.
//!
//! [`DSAMap`] and [`DSASet`] compact pending updates automatically. Explicit
//! compaction merges those same updates, but it also asks the underlying
//! buffers to release spare capacity.

#![forbid(unsafe_code)]

pub mod map;
pub mod set;
mod storage;

pub use map::DSAMap;
pub use set::DSASet;
