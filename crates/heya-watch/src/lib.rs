//! Tells which files changed below some folders, once it is quiet.
mod tree;

use std::{
    collections::HashSet,
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub use tree::{News, PassOver, Tree};

/// More changes than this are one reason to look at everything. A program that
/// tidies a library changes some thousand names in the time of one wait, and
/// those must stay single, to be told from the changes of others.
const MOST: usize = 100_000;

/// Changes go on for a while. A look waits for some quiet, but not longer than
/// this after the first change.
pub const LATEST: Duration = Duration::from_secs(300);

/// What changed since the last look.
#[derive(Debug, Default)]
pub struct Changes {
    pub paths: HashSet<PathBuf>,
    /// Look at everything.
    pub all: bool,
}

impl Changes {
    fn none(&self) -> bool {
        !self.all && self.paths.is_empty()
    }

    fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        if !self.all {
            self.paths.extend(paths);
            if self.paths.len() > MOST {
                *self = Self {
                    all: true,
                    ..Default::default()
                };
            }
        }
    }
}

/// How to watch.
#[derive(Clone, Copy)]
pub struct Options {
    /// This long without news before a look.
    pub quiet: Duration,
    /// Ask for a look at everything at once, for what changed before.
    pub begin: bool,
    /// Which folders to leave out, with all below them. Only Linux asks.
    pub pass_over: PassOver,
    /// Which names of files count. Others, such as a file that is still
    /// written under a hidden name, are not told.
    pub counts: fn(&OsStr) -> bool,
}

pub struct Watch {
    tree: Tree,
    news: Arc<Mutex<Changes>>,
    waiting: Changes,
    since: Option<Instant>,
    due: Option<Instant>,
    quiet: Duration,
    /// Each folder as it was given, and by the name that events carry.
    folders: Vec<(PathBuf, PathBuf)>,
}

impl Watch {
    pub fn new(folders: &[PathBuf], options: Options) -> io::Result<Self> {
        let news = Arc::new(Mutex::new(Changes {
            all: options.begin,
            ..Default::default()
        }));
        let told = news.clone();
        let tree = Tree::start(folders, options.pass_over, move |change| {
            let mut told = told.lock().unwrap_or_else(|error| error.into_inner());
            match change {
                News::Changed(path) => {
                    if path.file_name().is_none_or(options.counts) {
                        told.add([path]);
                    }
                }
                News::Lost => told.all = true,
            }
        })?;
        let real = |folder: &PathBuf| std::fs::canonicalize(folder).unwrap_or(folder.clone());
        Ok(Self {
            tree,
            news,
            waiting: Changes::default(),
            since: None,
            due: None,
            quiet: options.quiet,
            folders: folders.iter().map(|one| (one.clone(), real(one))).collect(),
        })
    }

    /// See [`Tree::over`].
    pub fn over(&self) -> Option<Option<io::Error>> {
        self.tree.over()
    }

    /// Take over the news, and say whether it is time to look.
    pub fn due(&mut self, now: Instant) -> bool {
        let news =
            std::mem::take(&mut *self.news.lock().unwrap_or_else(|error| error.into_inner()));
        if !news.none() {
            self.waiting.all |= news.all;
            self.waiting.add(news.paths);
            let latest = *self.since.get_or_insert(now) + LATEST;
            self.due = Some((now + self.quiet).min(latest));
        }
        self.due.is_some_and(|due| due <= now)
    }

    /// What to look at.
    pub fn changes(&self) -> &Changes {
        &self.waiting
    }

    /// The number of the watched folder that holds this path, and the path in it.
    pub fn place<'a>(&self, path: &'a Path) -> Option<(usize, &'a Path)> {
        let inside = |(given, real): &(PathBuf, PathBuf)| {
            path.strip_prefix(given)
                .or_else(|_| path.strip_prefix(real))
                .ok()
        };
        self.folders
            .iter()
            .enumerate()
            .find_map(|(n, folder)| Some((n, inside(folder)?)))
    }

    /// The look cannot be now. Ask again after this time.
    pub fn later(&mut self, now: Instant, wait: Duration) {
        self.due = Some(now + wait);
    }

    /// The look is done. New changes begin a new wait.
    pub fn done(&mut self) {
        (self.waiting, self.since, self.due) = (Changes::default(), None, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUIET: Duration = Duration::from_secs(10);

    fn watch(folder: &Path, begin: bool) -> Watch {
        let options = Options {
            quiet: QUIET,
            begin,
            pass_over: |_| false,
            counts: |name| !name.to_string_lossy().starts_with('.'),
        };
        Watch::new(&[folder.to_owned()], options).unwrap()
    }

    #[test]
    fn a_look_waits_for_quiet_but_not_for_ever() {
        let folder = tempfile::tempdir().unwrap();
        let mut watch = watch(folder.path(), false);
        let start = Instant::now();
        // Without the news of the system, which come when they want.
        watch.news = Arc::default();
        assert!(!watch.due(start + LATEST));
        let mut due = None;
        for second in 0..400 {
            let now = start + Duration::from_secs(second);
            watch.news.lock().unwrap().add([PathBuf::from("/x")]);
            if watch.due(now) {
                due = Some(second);
                break;
            }
        }
        assert_eq!(due, Some(LATEST.as_secs()));
        watch.done();
        watch.news.lock().unwrap().add([PathBuf::from("/x")]);
        assert!(!watch.due(start));
        assert!(!watch.due(start + QUIET / 2));
        assert!(watch.due(start + QUIET));
        assert_eq!(watch.changes().paths.len(), 1);
    }

    #[test]
    fn a_new_file_is_told_with_its_place() {
        let folder = tempfile::tempdir().unwrap();
        let mut watch = watch(folder.path(), false);
        let start = Instant::now();
        let mut found = false;
        // The system may begin to tell a moment later.
        for n in 0..100 {
            std::fs::write(folder.path().join(format!("{n}.mkv")), "x").unwrap();
            std::fs::write(folder.path().join(".half"), "x").unwrap();
            std::thread::sleep(Duration::from_millis(50));
            watch.due(start);
            let mut paths = watch.changes().paths.iter();
            if paths.any(|path| path.extension().is_some_and(|end| end == "mkv")) {
                found = true;
                break;
            }
        }
        assert!(found);
        for path in &watch.changes().paths {
            assert!(!path.ends_with(".half"));
            assert_eq!(watch.place(path).map(|(n, _)| n), Some(0));
        }
        assert!(watch.place(Path::new("/elsewhere/x")).is_none());
    }

    #[test]
    fn too_many_changes_ask_for_everything() {
        let mut changes = Changes::default();
        changes.add((0..=MOST).map(|n| PathBuf::from(n.to_string())));
        assert!(changes.all && changes.paths.is_empty());
    }
}
