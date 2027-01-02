//! Whether a folder is the one that was scanned.
//!
//! The number that a file system gives a folder keeps an empty mount point or
//! another disk from taking the place of a library. It also changes while the
//! files stay: after a restart for some file systems, when the files move to
//! another disk, and when a library is read from the disk instead of a share.
//! So the files decide.
use std::{io, path::PathBuf, time::Duration};

use futures_util::{StreamExt, stream};
use heya_files::{Error, Kind, Volume};

use crate::Version;

/// So many saved files are looked at.
pub const SAMPLE: usize = 200;
/// At the same time. Other programs use the disk too.
const AT_ONCE: usize = 4;

/// Some of the saved files, spread evenly over all folders. They have to come
/// in the order of their paths.
pub fn sample<T>(saved: &[T]) -> impl Iterator<Item = &T> {
    let count = saved.len().min(SAMPLE);
    (0..count).map(move |n| &saved[n * saved.len() / count])
}

/// What a look at a sample found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Proof {
    /// There as they were saved.
    pub same: usize,
    /// There with another size or time.
    pub different: usize,
    /// Not there.
    pub gone: usize,
}

impl Proof {
    pub fn looked_at(self) -> usize {
        self.same + self.different + self.gone
    }

    /// Nine of ten. A few files may have gone or changed while nobody looked.
    /// No saved files hold as well, because nothing can be lost: a caller that
    /// needs a proof asks for [`Proof::looked_at`] too.
    pub fn holds(self) -> bool {
        self.same * 10 >= self.looked_at() * 9
    }
}

/// Look for these files in the folder. One that does not answer, also not
/// within `patience`, is an error: it says nothing about the files.
pub async fn prove(
    volume: &Volume,
    files: impl IntoIterator<Item = (PathBuf, Version)>,
    patience: Duration,
) -> Result<Proof, Error> {
    let looks = files.into_iter().map(|(path, saved)| async move {
        match volume.stat(&path).await {
            Ok(stat) => Ok(Some(stat.kind == Kind::File && saved.is((&stat).into()))),
            Err(Error::NotFound(_)) => Ok(None),
            // A file is where a folder was.
            Err(Error::Io(error)) if error.kind() == io::ErrorKind::NotADirectory => Ok(None),
            Err(error) => Err(error),
        }
    });
    let count = async {
        let mut proof = Proof::default();
        let mut looks = stream::iter(looks).buffer_unordered(AT_ONCE);
        while let Some(found) = looks.next().await {
            *match found? {
                Some(true) => &mut proof.same,
                Some(false) => &mut proof.different,
                None => &mut proof.gone,
            } += 1;
        }
        Ok(proof)
    };
    tokio::time::timeout(patience, count)
        .await
        .unwrap_or_else(|_| Err(Error::Unreachable(io::ErrorKind::TimedOut.into())))
}

#[cfg(test)]
#[path = "folder_tests.rs"]
mod tests;
