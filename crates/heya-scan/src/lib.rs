//! Rules for a scan of media folders that hold without a database: whether a
//! file is the saved one, whether a folder is the one that was scanned, and
//! whether so much is gone that a disk may be away.
mod folder;
mod loss;
mod version;

pub use folder::{Proof, SAMPLE, prove, sample};
pub use loss::{emptied, too_many};
pub use version::{Version, same_time};
