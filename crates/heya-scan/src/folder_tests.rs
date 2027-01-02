use super::*;
use futures_util::future::BoxFuture;
use heya_files::{Entry, Identity, Opened, Remote, Stat};
use std::{fs, path::Path, sync::Arc};

const PATIENCE: Duration = Duration::from_secs(5);

/// Files with their versions as the folder tells them.
async fn library(folder: &Path, count: usize) -> Vec<(PathBuf, Version)> {
    let volume = Volume::local(folder.to_str().unwrap(), None);
    let mut saved = Vec::new();
    for n in 0..count {
        let path = PathBuf::from(format!("Tide {n:02}/one.mkv"));
        fs::create_dir(folder.join(path.parent().unwrap())).unwrap();
        fs::write(folder.join(&path), "x".repeat(n + 1)).unwrap();
        let stat = volume.stat(&path).await.unwrap();
        saved.push((path, Version::from(&stat)));
    }
    saved
}

#[test]
fn a_sample_is_spread_over_all_folders() {
    let saved: Vec<usize> = (0..1_000).collect();
    let found: Vec<_> = sample(&saved).copied().collect();
    assert_eq!((found.len(), found[1], found[SAMPLE - 1]), (SAMPLE, 5, 995));
    assert_eq!(sample(&[1, 2, 3]).count(), 3);
    assert_eq!(sample::<u8>(&[]).count(), 0);
}

#[test]
fn nearly_all_files_have_to_be_there() {
    let proof = |same, gone| Proof {
        same,
        gone,
        different: 0,
    };
    assert!(proof(200, 0).holds() && proof(180, 20).holds());
    assert!(!proof(179, 21).holds() && !proof(0, 1).holds());
    // Of a few files, each one counts.
    assert!(proof(3, 0).holds() && !proof(2, 1).holds());
    assert!(proof(0, 0).holds() && proof(0, 0).looked_at() == 0);
}

#[tokio::test]
async fn the_files_say_whether_it_is_the_same_folder() {
    let disk = tempfile::tempdir().unwrap();
    let saved = library(disk.path(), 10).await;
    let volume = Volume::local(disk.path().to_str().unwrap(), None);
    let look = async || prove(&volume, saved.clone(), PATIENCE).await.unwrap();
    assert_eq!(look().await.same, 10);

    fs::remove_dir_all(disk.path().join("Tide 03")).unwrap();
    assert!(look().await.holds());
    fs::write(disk.path().join("Tide 04/one.mkv"), "other").unwrap();
    // A file is where a folder was, and a folder where a file was.
    fs::remove_dir_all(disk.path().join("Tide 05")).unwrap();
    fs::write(disk.path().join("Tide 05"), "").unwrap();
    fs::remove_file(disk.path().join("Tide 06/one.mkv")).unwrap();
    fs::create_dir(disk.path().join("Tide 06/one.mkv")).unwrap();
    let proof = look().await;
    assert_eq!((proof.same, proof.different, proof.gone), (6, 2, 2));
    assert!(!proof.holds());

    // An empty mount point, or another disk.
    let other = tempfile::tempdir().unwrap();
    let other = Volume::local(other.path().to_str().unwrap(), None);
    let proof = prove(&other, saved.clone(), PATIENCE).await.unwrap();
    assert_eq!((proof.gone, proof.holds()), (10, false));
}

/// A share of which some files are there, and that then fails or hangs.
struct Broken {
    hangs: bool,
}

impl Remote for Broken {
    fn list<'a>(&'a self, _: &'a Path) -> BoxFuture<'a, Result<Vec<Entry>, Error>> {
        unimplemented!()
    }
    fn stat<'a>(&'a self, path: &'a Path) -> BoxFuture<'a, Result<Stat, Error>> {
        Box::pin(async move {
            if !path.starts_with("Tide 09") {
                return Err(Error::NotFound(io::ErrorKind::NotFound.into()));
            }
            if self.hangs {
                std::future::pending::<()>().await;
            }
            Err(Error::Unreachable(io::ErrorKind::ConnectionReset.into()))
        })
    }
    fn open<'a>(&'a self, _: &'a Path) -> BoxFuture<'a, Result<Opened, Error>> {
        unimplemented!()
    }
    fn stamp(&self, _: &Path, _: &Stat) -> String {
        unimplemented!()
    }
    fn object_key(&self, _: &Stat) -> Option<String> {
        unimplemented!()
    }
    fn identity(&self) -> BoxFuture<'_, Result<Identity, Error>> {
        unimplemented!()
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_does_not_answer_says_nothing_about_its_files() {
    let version = Version {
        size: 1,
        modified_ns: 0,
    };
    let saved = (0..10).map(|n| (PathBuf::from(format!("Tide {n:02}/one.mkv")), version));
    for hangs in [false, true] {
        let volume = Volume::Remote(Arc::new(Broken { hangs }));
        let found = prove(&volume, saved.clone(), PATIENCE).await;
        assert!(matches!(found, Err(Error::Unreachable(_))), "{found:?}");
    }
}
