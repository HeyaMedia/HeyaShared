use uuid::Uuid;

use super::{Location, Password};

/// The connection settings and credential for one folder. `id` names the folder:
/// connections are kept under it.
#[derive(Clone, Debug)]
pub struct Server {
    pub id: Uuid,
    pub host: String,
    pub port: u16,
    pub share: String,
    pub username: Option<Password>,
    pub password: Option<Password>,
    /// Whether this server may not be reached, as in offline mode.
    pub blocked: bool,
    /// A configuration update replaces pooled clients.
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl Server {
    pub fn location(&self, path: &str) -> Location {
        Location {
            host: self.host.clone(),
            port: self.port,
            share: self.share.clone(),
            path: path.into(),
        }
    }
}
