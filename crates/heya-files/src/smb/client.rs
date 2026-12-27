use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use smb2::{ClientConfig, ErrorKind, FileReader, ListOptions, SmbClient, Tree, client::Connection};
use tokio::sync::RwLock;
use uuid::Uuid;

use super::{Entry, Error, Kind, Server, nanos, url};

/// A silent server fails requests after this. Shorter limits misjudge a NAS
/// that is spinning up its disks.
const RESPONSE: Duration = Duration::from_secs(15);
const IDLE: Duration = Duration::from_secs(300);

/// Scans and playback use separate connections, so a scan cannot starve streaming.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Purpose {
    Scan,
    Playback,
}

type Key = (Uuid, String, Purpose);
static CLIENTS: LazyLock<Mutex<HashMap<Key, Arc<Client>>>> = LazyLock::new(Default::default);

/// The pooled client for a server's share. It connects on first use and
/// disconnects after five idle minutes.
pub fn client(server: &Server, purpose: Purpose) -> Arc<Client> {
    let mut clients = CLIENTS.lock().unwrap_or_else(|e| e.into_inner());
    let key = (server.id, server.share.clone(), purpose);
    match clients.get(&key) {
        Some(client) if client.server.updated_at == server.updated_at => client.clone(),
        _ => {
            let client = Arc::new(Client::new(server.clone(), purpose));
            clients.insert(key, client.clone());
            client
        }
    }
}

/// Drop the pooled clients of a changed or deleted server. Holders keep theirs until they let go.
pub fn forget(id: Uuid) {
    CLIENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(server, ..), _| *server != id);
}

/// One `SmbClient` and its share.
pub struct Client {
    server: Server,
    purpose: Purpose,
    live: tokio::sync::Mutex<Option<Arc<Live>>>,
    used: Mutex<Instant>,
    /// Running operations and open files. The connection stays while any remain.
    active: AtomicUsize,
    /// Names ending in a period or space that opened only as themselves.
    plain: Mutex<HashSet<String>>,
    /// A verified Samba device renumbering for this path and connection pool.
    pub mount_proof: tokio::sync::Mutex<Option<(String, u64, Instant)>>,
}

struct Live {
    _client: SmbClient, // keeps the reviver and its credentials
    conn: Connection,
    tree: RwLock<Arc<Tree>>,
}

impl Live {
    async fn connect(server: &Server) -> smb2::Result<Self> {
        let mut client = SmbClient::connect(config(server)).await?;
        let tree = client.connect_share(&server.share).await?;
        Ok(Self {
            conn: client.connection().clone(),
            _client: client,
            tree: RwLock::new(Arc::new(tree)),
        })
    }
}

pub(super) fn config(server: &Server) -> ClientConfig {
    let (domain, username) = match &server.username {
        Some(name) => match name.expose().split_once('\\') {
            Some((domain, user)) => (domain.into(), user.into()),
            None => (String::new(), name.expose().to_owned()),
        },
        None => (String::new(), "Guest".into()),
    };
    ClientConfig {
        addr: if server.blocked {
            "127.0.0.1:1".into()
        } else {
            url::addr(&server.host, server.port)
        },
        username,
        domain,
        password: server
            .password
            .as_ref()
            .map(|p| p.expose().to_owned())
            .unwrap_or_default(),
        auto_reconnect: true,
        response_timeout: Some(RESPONSE),
        ..Default::default()
    }
}

/// Keeps a client connected while an operation runs or a file is open.
struct Hold(Arc<Client>);

impl Hold {
    fn new(client: &Arc<Client>) -> Self {
        client.active.fetch_add(1, Ordering::AcqRel);
        Self(client.clone())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        *self.0.used.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Close the connection once nothing has used it for `IDLE`.
async fn idle(pooled: Weak<Client>) {
    let mut wait = IDLE;
    loop {
        tokio::time::sleep(wait).await;
        let Some(client) = pooled.upgrade() else {
            return;
        };
        let mut live = client.live.lock().await;
        let quiet = client
            .used
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .elapsed();
        if client.active.load(Ordering::Acquire) > 0 {
            wait = IDLE;
        } else if quiet >= IDLE {
            *live = None;
            tracing::debug!(server = %client.server.id, purpose = ?client.purpose, "closed idle SMB connection");
            return;
        } else {
            wait = IDLE - quiet;
        }
    }
}

/// Identifies a directory in the share. The 32-bit volume serial is not unique on its own.
#[derive(Clone, Debug)]
pub struct RootIdentity {
    pub host: String,
    pub share: String,
    pub volume_serial: Option<u32>,
    /// The directory, with its file ID when the server has one.
    pub entry: Entry,
}

impl Client {
    fn new(server: Server, purpose: Purpose) -> Self {
        Self {
            server,
            purpose,
            live: Default::default(),
            used: Mutex::new(Instant::now()),
            active: AtomicUsize::new(0),
            plain: Default::default(),
            mount_proof: tokio::sync::Mutex::new(None),
        }
    }

    pub fn purpose(&self) -> Purpose {
        self.purpose
    }

    /// Whether new requests still use this client. Changed settings replace it.
    pub fn pooled(self: &Arc<Self>) -> bool {
        let key = (self.server.id, self.server.share.clone(), self.purpose);
        let clients = CLIENTS.lock().unwrap_or_else(|e| e.into_inner());
        clients.get(&key).is_some_and(|one| Arc::ptr_eq(one, self))
    }

    async fn live(self: &Arc<Self>) -> Result<Arc<Live>, Error> {
        let mut slot = self.live.lock().await;
        if let Some(live) = &*slot {
            return Ok(live.clone());
        }
        let live = Arc::new(Live::connect(&self.server).await?);
        tracing::debug!(server = %self.server.id, purpose = ?self.purpose, "connected SMB share");
        tokio::spawn(idle(Arc::downgrade(self)));
        *slot = Some(live.clone());
        Ok(live)
    }

    /// Revive the session and attach the share again, once for every task that saw it fail.
    async fn recover(&self, live: &Live, stale: &Arc<Tree>) -> Result<Arc<Tree>, Error> {
        live.conn.reconnect_if_needed().await?;
        let mut slot = live.tree.write().await;
        if Arc::ptr_eq(&slot, stale) {
            let mut conn = live.conn.clone();
            *slot = Arc::new(Tree::connect(&mut conn, &self.server.share).await?);
            tracing::info!(server = %self.server.id, purpose = ?self.purpose, "reconnected SMB share");
        }
        Ok(slot.clone())
    }

    /// Run a read-only operation. After a lost session, recover and retry once.
    async fn run<T, F, Fut>(self: &Arc<Self>, op: F) -> Result<T, Error>
    where
        F: Fn(Arc<Tree>, Connection) -> Fut,
        Fut: Future<Output = smb2::Result<T>>,
    {
        self.run_as(true, op).await
    }

    /// Without `again`, an operation whose answer got lost is not repeated: it
    /// may have happened.
    async fn run_as<T, F, Fut>(self: &Arc<Self>, again: bool, op: F) -> Result<T, Error>
    where
        F: Fn(Arc<Tree>, Connection) -> Fut,
        Fut: Future<Output = smb2::Result<T>>,
    {
        let _hold = Hold::new(self);
        let live = self.live().await?;
        let tree = live.tree.read().await.clone();
        match op(tree.clone(), live.conn.clone()).await {
            Err(error) if error.kind() == ErrorKind::ConnectionLost => {
                let tree = self.recover(&live, &tree).await?;
                if !again {
                    return Err(error.into());
                }
                Ok(op(tree, live.conn.clone()).await?)
            }
            result => Ok(result?),
        }
    }

    /// Run `op` on `path`. A name that ends in a period or space reaches the
    /// server in one of two forms, so a "not found" tries the other one.
    async fn at<T, F, Fut>(self: &Arc<Self>, path: &str, op: F) -> Result<T, Error>
    where
        F: Fn(Arc<Tree>, Connection, String) -> Fut,
        Fut: Future<Output = smb2::Result<T>>,
    {
        self.at_as(true, path, op).await
    }

    async fn at_as<T, F, Fut>(self: &Arc<Self>, again: bool, path: &str, op: F) -> Result<T, Error>
    where
        F: Fn(Arc<Tree>, Connection, String) -> Fut,
        Fut: Future<Output = smb2::Result<T>>,
    {
        let plain = self.plain.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut missing = None;
        for spelling in spellings(path, &plain) {
            let wire = spelling.wire.as_str();
            let done = self
                .run_as(again, |tree, conn| op(tree, conn, wire.to_owned()))
                .await;
            match done {
                Ok(value) => {
                    let mut plain = self.plain.lock().unwrap_or_else(|e| e.into_inner());
                    for (name, as_itself) in spelling.names {
                        if as_itself {
                            plain.insert(name);
                        } else {
                            plain.remove(&name);
                        }
                    }
                    return Ok(value);
                }
                Err(error) if error.kind == Kind::NotFound => missing = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(missing.unwrap_or_else(|| Error::new(Kind::Other, "invalid SMB path")))
    }

    /// Every entry except `.` and `..`, with file IDs when the server has them.
    pub async fn list(self: &Arc<Self>, dir: &str) -> Result<Vec<Entry>, Error> {
        let dir = url::path(dir)?;
        let options = ListOptions::new().index_numbers(true);
        let entries = self
            .at(&dir, |tree, mut conn, at| async move {
                tree.list_directory_with(&mut conn, &at, options).await
            })
            .await?;
        Ok(entries
            .into_iter()
            .filter(|e| e.name != "." && e.name != "..")
            .map(|e| Entry {
                is_dir: e.is_directory,
                reparse: e.attributes.is_reparse_point(),
                size: e.size,
                modified_ns: nanos(e.modified),
                changed_ns: nanos(e.changed),
                created_ns: nanos(e.created),
                file_id: e.index_number,
                name: e.name,
            })
            .collect())
    }

    /// One round trip, including the file ID.
    pub async fn stat(self: &Arc<Self>, path: &str) -> Result<Entry, Error> {
        let path = url::path(path)?;
        let (info, id) = self
            .at(&path, |tree, mut conn, at| async move {
                tree.stat_with_identity(&mut conn, &at).await
            })
            .await?;
        Ok(entry(&path, &info, id.map(|id| id.index_number)))
    }

    pub async fn root_identity(self: &Arc<Self>, path: &str) -> Result<RootIdentity, Error> {
        let path = url::path(path)?;
        let (info, id) = self
            .at(&path, |tree, mut conn, at| async move {
                tree.stat_with_identity(&mut conn, &at).await
            })
            .await?;
        Ok(RootIdentity {
            host: self.server.host.clone(),
            share: self.server.share.clone(),
            volume_serial: id.map(|id| id.volume_serial),
            entry: entry(&path, &info, id.map(|id| id.index_number)),
        })
    }

    /// Total and free bytes of the share.
    pub async fn space(self: &Arc<Self>) -> Result<(u64, u64), Error> {
        let info = self
            .run(|tree, mut conn| async move { tree.fs_info(&mut conn).await })
            .await?;
        Ok((info.total_bytes, info.free_bytes))
    }

    /// `path` for a name that is made now. Its folders keep the form that opened
    /// them last, and the name itself is stored as it is written.
    fn fresh(&self, path: &str) -> String {
        let plain = self.plain.lock().unwrap_or_else(|e| e.into_inner());
        let mut parts: Vec<String> = Vec::new();
        let mut so_far = String::new();
        let names: Vec<&str> = path.split('/').collect();
        for (n, name) in names.iter().enumerate() {
            if n > 0 {
                so_far.push('/');
            }
            so_far.push_str(name);
            let odd = name.ends_with(['.', ' ']);
            let as_itself = odd && (n + 1 == names.len() || plain.contains(&so_far));
            parts.push(format!("{name}{}", if as_itself { "\0" } else { "" }));
        }
        parts.join("/")
    }

    /// Give a file another name on this share, without a copy. A taken name is
    /// refused. After [`Kind::Unreachable`] nobody knows whether it happened.
    pub async fn rename(self: &Arc<Self>, from: &str, to: &str) -> Result<(), Error> {
        let (from, to) = (url::path(from)?, self.fresh(&url::path(to)?));
        self.at_as(false, &from, |tree, mut conn, at| {
            let to = to.clone();
            async move { tree.rename(&mut conn, &at, &to).await }
        })
        .await
    }

    /// Make one folder.
    pub async fn make_folder(self: &Arc<Self>, path: &str) -> Result<(), Error> {
        let at = &self.fresh(&url::path(path)?);
        self.run_as(false, |tree, mut conn| async move {
            tree.create_directory(&mut conn, at).await
        })
        .await
    }

    /// Remove a folder that is empty.
    pub async fn remove_folder(self: &Arc<Self>, path: &str) -> Result<(), Error> {
        self.at_as(false, &url::path(path)?, |tree, mut conn, at| async move {
            tree.delete_directory(&mut conn, &at).await
        })
        .await
    }

    pub async fn remove_file(self: &Arc<Self>, path: &str) -> Result<(), Error> {
        self.at_as(false, &url::path(path)?, |tree, mut conn, at| async move {
            tree.delete_file(&mut conn, &at).await
        })
        .await
    }

    /// Begin a file that is not there yet.
    pub async fn create(self: &Arc<Self>, path: &str) -> Result<Upload, Error> {
        let hold = Hold::new(self);
        let at = &self.fresh(&url::path(path)?);
        let writer = self
            .run_as(false, |tree, conn| async move {
                tree.create_file_writer_exclusive(conn, at).await
            })
            .await?;
        Ok(Upload {
            writer,
            _hold: hold,
        })
    }

    pub async fn open(self: &Arc<Self>, path: &str) -> Result<File, Error> {
        let path = url::path(path)?;
        let hold = Hold::new(self);
        let (tree, reader) = self
            .at(&path, |tree, conn, at| async move {
                let reader = tree.open_file_reader(conn, &at).await?;
                Ok((tree, reader))
            })
            .await?;
        let info = entry(
            &path,
            reader.info(),
            reader.version().identity.map(|id| id.index_number),
        );
        Ok(File {
            hold,
            info,
            reader: RwLock::new((tree, Arc::new(reader))),
        })
    }
}

struct Spelling {
    /// The path for `smb2`, where NUL asks for the name as itself.
    wire: String,
    /// Each name with two forms, and whether this spelling takes it as itself.
    names: Vec<(String, bool)>,
}

/// The ways to ask for `path`, the one that opened its folders last first. New
/// names start in the form that Macs write.
fn spellings(path: &str, plain: &HashSet<String>) -> Vec<Spelling> {
    let parts: Vec<&str> = path.split('/').collect();
    let odd: Vec<(usize, String)> = (0..parts.len())
        .filter(|&i| parts[i].ends_with(['.', ' ']))
        .map(|i| (i, parts[..=i].join("/")))
        .collect();
    // Only the deepest three are tried both ways.
    let open = odd.len().min(3);
    (0..1u32 << open)
        .map(|flip| {
            let mut wire: Vec<String> = parts.iter().map(|&part| part.into()).collect();
            let names = odd
                .iter()
                .enumerate()
                .map(|(n, (i, name))| {
                    let back = odd.len() - 1 - n;
                    let as_itself = plain.contains(name) != (back < open && flip >> back & 1 == 1);
                    if as_itself {
                        wire[*i].push('\0');
                    }
                    (name.clone(), as_itself)
                })
                .collect();
            Spelling {
                wire: wire.join("/"),
                names,
            }
        })
        .collect()
}

/// A file on its way to a share.
pub struct Upload {
    writer: smb2::FileWriter,
    _hold: Hold,
}

impl Upload {
    pub async fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        Ok(self.writer.write_chunk(data).await?)
    }

    /// Wait until the server has every byte on its disk.
    pub async fn finish(self) -> Result<u64, Error> {
        Ok(self.writer.finish().await?)
    }

    /// Give up. The half file stays, for the caller to remove.
    pub async fn stop(self) {
        _ = self.writer.abort().await;
    }
}

fn entry(path: &str, info: &smb2::FileInfo, file_id: Option<u64>) -> Entry {
    Entry {
        name: path.rsplit('/').next().unwrap_or_default().into(),
        is_dir: info.is_directory,
        reparse: info.attributes.is_reparse_point(),
        size: info.size,
        modified_ns: nanos(info.modified),
        changed_ns: nanos(info.changed),
        created_ns: nanos(info.created),
        file_id,
    }
}

/// An open file. Reads at different offsets may run concurrently.
pub struct File {
    hold: Hold,
    info: Entry,
    reader: RwLock<(Arc<Tree>, Arc<FileReader>)>,
}

impl File {
    /// Attributes from the open, including the file ID when the server has one.
    pub fn info(&self) -> &Entry {
        &self.info
    }

    /// Up to `len` bytes. Fewer only at the end of the file. After a lost
    /// session the file is opened again, or fails with `Kind::Changed`.
    pub async fn read_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, Error> {
        let (tree, reader) = self.reader.read().await.clone();
        match reader.read_at(offset, len).await {
            Err(error) if error.kind() == ErrorKind::ConnectionLost => {
                let client = &self.hold.0;
                let live = client.live().await?;
                let fresh = client.recover(&live, &tree).await?;
                let mut slot = self.reader.write().await;
                if Arc::ptr_eq(&slot.1, &reader) {
                    let reopened = fresh.reopen_file_reader(live.conn.clone(), &reader).await?;
                    *slot = (fresh, Arc::new(reopened));
                }
                let reader = slot.1.clone();
                drop(slot);
                Ok(reader.read_at(offset, len).await?)
            }
            result => Ok(result?),
        }
    }
}

/// The disk shares of a server, without the administrative ones, using a temporary client.
pub async fn shares(server: &Server) -> Result<Vec<String>, Error> {
    let mut client = SmbClient::connect(config(server)).await?;
    let shares = client.list_shares().await?;
    Ok(shares.into_iter().map(|share| share.name).collect())
}

/// Validate a directory using a temporary client, before the path is committed.
pub(super) async fn probe_directory(server: Server, path: &str) -> Result<Entry, Error> {
    let client = Arc::new(Client::new(server, Purpose::Scan));
    tokio::time::timeout(RESPONSE, client.stat(path))
        .await
        .map_err(|_| Error::new(Kind::Unreachable, "SMB server did not answer in time"))?
}

#[cfg(test)]
mod spelling_tests {
    use super::*;

    fn wires(path: &str, plain: &[&str]) -> Vec<String> {
        let plain = plain.iter().map(|&name| name.into()).collect();
        spellings(path, &plain)
            .into_iter()
            .map(|s| s.wire)
            .collect()
    }

    #[test]
    fn names_ending_in_a_period_or_space_are_asked_for_in_both_forms() {
        assert_eq!(wires("A/B.flac", &[]), ["A/B.flac"]);
        assert_eq!(wires("A./x", &[]), ["A./x", "A.\0/x"]);
        assert_eq!(wires("A./x", &["A."]), ["A.\0/x", "A./x"]);
        // A known folder keeps its form while the deeper name is tried.
        assert_eq!(
            wires("A./B ", &["A."]),
            ["A.\0/B ", "A.\0/B \0", "A./B ", "A./B \0"]
        );
        use smb2::name::encode_name;
        assert_eq!(encode_name("D.I.E."), "D.I.E\u{f029}");
        assert_eq!(encode_name("D.I.E.\0"), "D.I.E.");
        assert_eq!(encode_name("a:b \0"), "a\u{f022}b ");
    }
}
