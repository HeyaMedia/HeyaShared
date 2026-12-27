//! Bring media files into a folder, move them within it and take them out
//! again, on this computer or on a share without a mount.
//!
//! Nothing here writes over a file or deletes one: a taken name is refused, and
//! what has to go moves into the trash of the folder. Each step says what it
//! did, so that the caller can write it down and [`Place::undo`] it.
use std::{
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    Kind, Purpose, Share, Stat, Volume, smb,
    write::{self, Refused, Seen},
};

/// Where removed files lie, as `TRASH/REMOVAL/OLD/PATH`. Scans pass over it.
pub const TRASH: &str = ".heya-trash";

const CHUNK: usize = 1 << 20;

#[derive(Debug)]
pub enum Error {
    /// The file to move is not there.
    Gone,
    /// It is not the file that the caller saw.
    Changed,
    /// Another file has the new name. On a share, or on a disk that does not
    /// tell case apart, this includes a name that differs only in case.
    Taken,
    /// The path leaves the folder or leads through a link.
    Outside,
    /// The folder is not the known one, for example an empty mount point.
    OtherFolder,
    /// Both names lie on different disks. Copy the file instead.
    OtherDisk,
    /// The share or the disk cannot do this.
    Unsupported,
    Denied,
    Full,
    Cancelled,
    /// No answer. The step may have happened: look with [`Place::seen`].
    Unreachable,
    Io(io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gone => "the file is not there",
            Self::Changed => "the file is not the one that was seen",
            Self::Taken => "another file has this name",
            Self::Outside => "the path leaves the folder or follows a link",
            Self::OtherFolder => "this is not the known folder",
            Self::OtherDisk => "both names lie on different disks",
            Self::Unsupported => "the folder cannot do this",
            Self::Denied => "no right to write here",
            Self::Full => "the disk is full",
            Self::Cancelled => "cancelled",
            Self::Unreachable => "the folder does not answer",
            Self::Io(error) => return write!(f, "{error}"),
        })
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        use io::ErrorKind::*;
        match error.kind() {
            NotFound => Self::Gone,
            AlreadyExists => Self::Taken,
            CrossesDevices => Self::OtherDisk,
            PermissionDenied | ReadOnlyFilesystem => Self::Denied,
            StorageFull | QuotaExceeded => Self::Full,
            Unsupported => Self::Unsupported,
            kind if super::outage(kind) => Self::Unreachable,
            _ => Self::Io(error),
        }
    }
}

impl From<super::Error> for Error {
    fn from(error: super::Error) -> Self {
        match error {
            super::Error::NotFound(_) => Self::Gone,
            super::Error::Unreachable(_) => Self::Unreachable,
            super::Error::Outside => Self::Outside,
            super::Error::Changed => Self::Changed,
            super::Error::Io(error) => error.into(),
        }
    }
}

impl From<smb::Error> for Error {
    fn from(error: smb::Error) -> Self {
        super::Error::from(error).into()
    }
}

impl From<Refused> for Error {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Outside => Self::Outside,
            Refused::Foreign => Self::Taken,
            Refused::Storage(error) | Refused::Io(error) => error.into(),
        }
    }
}

/// One change, with what is needed to take it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// Where the file was in this folder. `None` when it came from elsewhere.
    pub from: Option<PathBuf>,
    pub to: PathBuf,
    pub size: u64,
    pub modified_us: i64,
    /// The number of the file on its disk, before and after. It stays the same
    /// in a move.
    pub file_before: Option<u64>,
    pub file_after: Option<u64>,
    /// Of a copy: the checksum that was read back.
    pub sha256: Option<[u8; 32]>,
}

impl Step {
    pub fn seen(&self) -> Seen {
        Seen {
            size: self.size,
            modified_us: self.modified_us,
        }
    }
}

#[derive(Clone)]
enum At {
    Here(PathBuf),
    Share(Arc<Share>),
}

/// A folder to write in.
#[derive(Clone)]
pub struct Place {
    at: At,
    volume: Volume,
    known: Option<String>,
}

impl Place {
    /// `root` is an absolute path that leads through no link.
    pub fn local(root: &Path) -> Self {
        Self {
            at: At::Here(root.to_owned()),
            volume: Volume::Local(Arc::new(super::Local::new(root.to_owned(), None))),
            known: None,
        }
    }

    pub fn share(server: &smb::Server, root: &str) -> Self {
        let share = Arc::new(Share::new(server, root, Purpose::Scan));
        Self {
            at: At::Share(share.clone()),
            volume: Volume::Remote(share),
            known: None,
        }
    }

    /// Write only while the folder has this [`super::Identity::stable`].
    pub fn known_as(mut self, stable: String) -> Self {
        self.known = Some(stable);
        self
    }

    /// To list and read the folder.
    pub fn volume(&self) -> &Volume {
        &self.volume
    }

    /// Total and free bytes. `None` when they are not known.
    pub async fn space(&self) -> Option<(u64, u64)> {
        match &self.at {
            At::Here(root) => {
                let root = root.clone();
                blocking(move || Ok(space(&root))).await.ok()?
            }
            At::Share(share) => {
                let found = share.client().space().await.ok()?;
                (found.0 > 0).then_some(found)
            }
        }
    }

    /// The file under this name, to give to a step. `None` when there is none.
    pub async fn seen(&self, path: &Path) -> Result<Option<Seen>, Error> {
        Ok(self.look(path).await?.map(|stat| seen(&stat)))
    }

    async fn look(&self, path: &Path) -> Result<Option<Stat>, Error> {
        inside(path)?;
        match self.volume.stat(path).await {
            Ok(stat) if stat.kind == Kind::File => Ok(Some(stat)),
            Ok(_) => Err(Error::Outside),
            Err(super::Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn check(&self) -> Result<(), Error> {
        let Some(known) = &self.known else {
            return Ok(());
        };
        match self.volume.identity().await {
            Ok(found) if found.stable == *known => Ok(()),
            Err(super::Error::Unreachable(_)) => Err(Error::Unreachable),
            _ => Err(Error::OtherFolder),
        }
    }

    async fn the(&self, path: &Path, wanted: Seen) -> Result<Stat, Error> {
        let stat = self.look(path).await?.ok_or(Error::Gone)?;
        if same(seen(&stat), wanted) {
            Ok(stat)
        } else {
            Err(Error::Changed)
        }
    }

    /// Give a file another name in this folder. Nothing is copied, and missing
    /// folders are made.
    pub async fn relocate(&self, from: &Path, to: &Path, file: Seen) -> Result<Step, Error> {
        inside(to)?;
        self.check().await?;
        let before = self.the(from, file).await?;
        match &self.at {
            At::Here(root) => {
                let (root, from, to) = (root.clone(), from.to_owned(), to.to_owned());
                let there = blocking(move || Ok(write::relocate(&root, &from, &to, file)?)).await?;
                if !there {
                    return Err(Error::Gone);
                }
            }
            At::Share(share) => {
                folders(share, to).await?;
                let client = share.client();
                match client.rename(&share.path(from)?, &share.path(to)?).await {
                    // The answer got lost. The file itself says what happened.
                    Err(error) if error.kind == smb::Kind::Unreachable => {
                        let moved = self.look(to).await?.is_some_and(|stat| {
                            stat.file_id.is_some() && stat.file_id == before.file_id
                        });
                        if !moved || self.look(from).await?.is_some() {
                            return Err(Error::Unreachable);
                        }
                    }
                    done => done?,
                }
            }
        }
        let after = self.look(to).await?.ok_or(Error::Changed)?;
        let step = step(Some(from), to, &before, &after);
        if before.file_id != after.file_id || !same(seen(&after), file) {
            // Another file took the old name between the look and the move.
            if let At::Share(share) = &self.at {
                let (back, now) = (share.path(from)?, share.path(to)?);
                share.client().rename(&now, &back).await?;
            }
            return Err(Error::Changed);
        }
        Ok(step)
    }

    /// A second name for a file of this folder. A share cannot do it: this says
    /// [`Error::Unsupported`] and copies nothing instead.
    pub async fn hardlink(&self, from: &Path, to: &Path, file: Seen) -> Result<Step, Error> {
        inside(to)?;
        self.check().await?;
        let before = self.the(from, file).await?;
        let At::Here(root) = &self.at else {
            return Err(Error::Unsupported);
        };
        let (root, old, new) = (root.clone(), from.to_owned(), to.to_owned());
        if !blocking(move || Ok(write::hardlink(&root, &old, &new, file)?)).await? {
            return Err(Error::Gone);
        }
        let after = self.look(to).await?.ok_or(Error::Changed)?;
        // Taking it back must not take the first name away.
        Ok(Step {
            from: None,
            ..step(None, to, &before, &after)
        })
    }

    /// Copy a file of `size` bytes into this folder. It is written under a
    /// hidden name, read back and compared, and only then gets its own name.
    /// `progress` gets the bytes that are written so far.
    pub async fn bring(
        &self,
        source: impl AsyncRead + Unpin,
        size: u64,
        to: &Path,
        cancel: &CancellationToken,
        progress: impl FnMut(u64),
    ) -> Result<Step, Error> {
        inside(to)?;
        self.check().await?;
        if self.look(to).await?.is_some() {
            return Err(Error::Taken);
        }
        let sum = match &self.at {
            At::Here(root) => {
                self.bring_here(root, source, size, to, cancel, progress)
                    .await?
            }
            At::Share(share) => {
                self.bring_there(share, source, size, to, cancel, progress)
                    .await?
            }
        };
        let after = self.look(to).await?.ok_or(Error::Changed)?;
        Ok(Step {
            file_before: None,
            sha256: Some(sum),
            ..step(None, to, &after, &after)
        })
    }

    async fn bring_here(
        &self,
        root: &Path,
        source: impl AsyncRead + Unpin,
        size: u64,
        to: &Path,
        cancel: &CancellationToken,
        progress: impl FnMut(u64),
    ) -> Result<[u8; 32], Error> {
        let (root, to) = (root.to_owned(), to.to_owned());
        let part = blocking(move || Ok(write::Part::new(&root, &to)?)).await?;
        let mut file = tokio::fs::File::from_std(part.file()?);
        let written = Copy::new(source, size, cancel, progress)
            .run(async |data| Ok(file.write_all(data).await?))
            .await?;
        file.sync_all().await?;
        file.rewind().await?;
        if checksum(&mut file, size, cancel).await? != written {
            return Err(Error::Changed);
        }
        blocking(move || Ok(part.finish()?)).await?;
        Ok(written)
    }

    async fn bring_there(
        &self,
        share: &Share,
        source: impl AsyncRead + Unpin,
        size: u64,
        to: &Path,
        cancel: &CancellationToken,
        progress: impl FnMut(u64),
    ) -> Result<[u8; 32], Error> {
        folders(share, to).await?;
        let name = format!(".heya-{}.part", Uuid::new_v4().simple());
        let part = to.with_file_name(name);
        let (client, at) = (share.client(), share.path(&part)?);
        let mut upload = client.create(&at).await?;
        let copied = Copy::new(source, size, cancel, progress)
            .run(async |data| Ok(upload.write(data).await?))
            .await;
        let done = async {
            let written = match copied {
                Ok(written) => written,
                Err(error) => {
                    upload.stop().await;
                    return Err(error);
                }
            };
            if upload.finish().await? != size {
                return Err(Error::Changed);
            }
            let stat = self.look(&part).await?.ok_or(Error::Changed)?;
            let stamp = self.volume.stamp(&part, &stat);
            let mut file = self.volume.checked(&part, &stamp).await?;
            if checksum(&mut file, size, cancel).await? != written {
                return Err(Error::Changed);
            }
            drop(file);
            self.relocate(&part, to, seen(&stat)).await?;
            Ok(written)
        }
        .await;
        if done.is_err() {
            // Only ever this hidden name, which nobody else has. When the
            // connection broke, the first call only finds that out.
            for _ in 0..3 {
                match client.remove_file(&at).await {
                    Err(error) if error.kind == smb::Kind::Unreachable => {}
                    _ => break,
                }
            }
        }
        done
    }

    /// Move a file into the trash of this folder. `removal` groups what left
    /// together.
    pub async fn discard(&self, removal: Uuid, path: &Path, file: Seen) -> Result<Step, Error> {
        inside(path)?;
        let to = Path::new(TRASH).join(removal.to_string()).join(path);
        self.relocate(path, &to, file).await
    }

    /// Take a step back. A moved file returns to its old name. One that came
    /// from elsewhere goes into the trash as `removal`.
    pub async fn undo(&self, step: &Step, removal: Uuid) -> Result<Step, Error> {
        match &step.from {
            Some(from) => self.relocate(&step.to, from, step.seen()).await,
            None => self.discard(removal, &step.to, step.seen()).await,
        }
    }

    /// Remove the folders above a file that left, as long as they are empty.
    pub async fn tidy(&self, file: &Path) -> Result<(), Error> {
        inside(file)?;
        self.check().await?;
        match &self.at {
            At::Here(root) => {
                let (root, file) = (root.clone(), file.to_owned());
                blocking(move || Ok(write::remove_empty(&root, &file)?)).await
            }
            At::Share(share) => {
                for folder in file.ancestors().skip(1) {
                    if folder.as_os_str().is_empty() {
                        break;
                    }
                    match share.client().remove_folder(&share.path(folder)?).await {
                        Err(error) if error.kind == smb::Kind::NotFound => {}
                        Err(error) if error.kind == smb::Kind::NotEmpty => break,
                        done => done?,
                    }
                }
                Ok(())
            }
        }
    }
}

/// A name that a local disk and a share both keep as it is: without characters
/// that a share does not allow, without a dot or space at its end, and not too
/// long. The ending of a file stays. `None` when nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    const MOST: usize = 240;
    let mut out = String::new();
    for c in name.chars() {
        match c {
            ':' => out.push_str(" -"),
            '/' | '\\' | '|' => out.push('-'),
            '"' => out.push('\''),
            '<' | '>' | '?' | '*' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    let mut out = words.join(" ");
    if out.len() > MOST {
        let ending = out
            .rfind('.')
            .filter(|&dot| dot > 0 && out.len() - dot <= 16)
            .map_or(String::new(), |dot| out.split_off(dot));
        let mut end = MOST - ending.len();
        while !out.is_char_boundary(end.min(out.len())) {
            end -= 1;
        }
        out.truncate(end);
        out.truncate(out.trim_end_matches(['.', ' ']).len());
        out.push_str(&ending);
    }
    out.truncate(out.trim_end_matches(['.', ' ']).len());
    let stem = out
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit() && c != '0'));
    if device {
        out.insert(0, '_');
    }
    (!out.is_empty()).then_some(out)
}

fn seen(stat: &Stat) -> Seen {
    Seen {
        size: stat.size,
        modified_us: stat.modified_ns.div_euclid(1_000),
    }
}

/// A share and a local folder round the time in different ways.
fn same(one: Seen, other: Seen) -> bool {
    one.size == other.size && one.modified_us.abs_diff(other.modified_us) <= 1_000
}

fn step(from: Option<&Path>, to: &Path, before: &Stat, after: &Stat) -> Step {
    Step {
        from: from.map(Path::to_owned),
        to: to.to_owned(),
        size: after.size,
        modified_us: seen(after).modified_us,
        file_before: before.file_id,
        file_after: after.file_id,
        sha256: None,
    }
}

/// Only plain names below the folder.
fn inside(path: &Path) -> Result<(), Error> {
    let plain = |part| matches!(part, Component::Normal(_));
    if path.as_os_str().is_empty() || !path.components().all(plain) {
        return Err(Error::Outside);
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| Error::Io(io::Error::other(error)))?
}

/// Make the folders of a new file. None of them may be a link.
async fn folders(share: &Share, file: &Path) -> Result<(), Error> {
    let client = share.client();
    let mut above: Vec<&Path> = file.ancestors().skip(1).collect();
    above.pop();
    for folder in above.into_iter().rev() {
        let at = share.path(folder)?;
        let found = match client.stat(&at).await {
            Err(error) if error.kind == smb::Kind::NotFound => {
                match client.make_folder(&at).await {
                    Err(error) if error.kind == smb::Kind::Taken => {}
                    made => made?,
                }
                client.stat(&at).await?
            }
            found => found?,
        };
        if !found.is_dir || found.reparse {
            return Err(Error::Outside);
        }
    }
    Ok(())
}

struct Copy<'a, S, P> {
    source: S,
    size: u64,
    cancel: &'a CancellationToken,
    progress: P,
}

impl<'a, S: AsyncRead + Unpin, P: FnMut(u64)> Copy<'a, S, P> {
    fn new(source: S, size: u64, cancel: &'a CancellationToken, progress: P) -> Self {
        Self {
            source,
            size,
            cancel,
            progress,
        }
    }

    /// Give every piece to `write`. Returns the checksum of all of them.
    async fn run(
        mut self,
        mut write: impl AsyncFnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<[u8; 32], Error> {
        let mut data = vec![0; CHUNK];
        let (mut sum, mut done) = (Sha256::new(), 0);
        loop {
            let read = tokio::select! {
                read = self.source.read(&mut data) => read?,
                () = self.cancel.cancelled() => return Err(Error::Cancelled),
            };
            if read == 0 {
                break;
            }
            done += read as u64;
            if done > self.size {
                return Err(Error::Changed);
            }
            sum.update(&data[..read]);
            write(&data[..read]).await?;
            (self.progress)(done);
        }
        if done != self.size {
            return Err(Error::Changed);
        }
        Ok(sum.finalize().into())
    }
}

async fn checksum(
    file: impl AsyncRead + Unpin,
    size: u64,
    cancel: &CancellationToken,
) -> Result<[u8; 32], Error> {
    Copy::new(file, size, cancel, |_| {})
        .run(async |_| Ok(()))
        .await
}

#[allow(clippy::unnecessary_cast)] // The types differ between systems.
fn space(root: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let root = std::ffi::CString::new(root.as_os_str().as_bytes()).ok()?;
    let mut found = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `root` ends with a zero and `found` is large enough.
    if unsafe { libc::statvfs(root.as_ptr(), found.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call succeeded, so it filled `found`.
    let found = unsafe { found.assume_init() };
    let block = found.f_frsize as u64;
    let (all, free) = (found.f_blocks as u64, found.f_bavail as u64);
    (all > 0).then_some((all * block, free * block))
}

#[cfg(test)]
#[path = "place_tests.rs"]
mod tests;
