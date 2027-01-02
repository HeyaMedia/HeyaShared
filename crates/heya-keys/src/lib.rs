//! Seals saved passwords and tokens with AES-256-GCM. The key lies in a private
//! file, never beside what it seals. Each text is bound to a scope, so it does
//! not open in another place.
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Nonce, Payload},
};
use anyhow::{Context, Result, anyhow, ensure};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use uuid::Uuid;
use zeroize::Zeroizing;

/// The name of how [`Keys::seal`] seals, to save beside the text.
pub const SCHEME: &str = "aes-256-gcm-v1";

/// One key and what it does. It is wiped from memory when it goes.
pub struct Keys {
    cipher: Aes256Gcm,
    key: Zeroizing<[u8; 32]>,
    /// The folder and the file, for errors.
    name: String,
}

impl Keys {
    /// Read the key in this file of a private folder, or make it once.
    pub fn load(folder: &Path, file: &str) -> Result<Self> {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        Ok(Self::new(key(folder, file)?, format!("{name}/{file}")))
    }

    fn new(key: Zeroizing<[u8; 32]>, name: String) -> Self {
        Self {
            cipher: Aes256Gcm::new_from_slice(&key[..]).expect("32-byte key"),
            key,
            name,
        }
    }

    /// Encode the nonce and the encrypted value together as hex text. `what`
    /// names the secret in errors.
    pub fn seal(&self, scope: &[u8], plain: &[u8], what: &str) -> Result<String> {
        let mut nonce = [0; 12];
        getrandom::fill(&mut nonce).context("generate a nonce")?;
        let sealed = self
            .cipher
            .encrypt(
                &Nonce::<Aes256Gcm>::from(nonce),
                Payload {
                    msg: plain,
                    aad: scope,
                },
            )
            .map_err(|_| anyhow!("encrypt {what}"))?;
        let mut encoded = hex::encode(nonce);
        encoded.push_str(&hex::encode(sealed));
        Ok(encoded)
    }

    /// The value that was sealed with this key for this scope.
    pub fn open(&self, scope: &[u8], text: &str, what: &str) -> Result<Zeroizing<Vec<u8>>> {
        let invalid = || anyhow!("invalid {what}");
        let bytes = hex::decode(text).map_err(|_| invalid())?;
        let (nonce, sealed) = bytes.split_at_checked(12).ok_or_else(invalid)?;
        let nonce: [u8; 12] = nonce.try_into().map_err(|_| invalid())?;
        let plain = self
            .cipher
            .decrypt(
                &Nonce::<Aes256Gcm>::from(nonce),
                Payload {
                    msg: sealed,
                    aad: scope,
                },
            )
            .map_err(|_| anyhow!("decrypt {what}. Restore {} from the backup", self.name))?;
        Ok(Zeroizing::new(plain))
    }

    /// Sign `message` with a key that is derived from this one for this
    /// `purpose` alone. The same input always gives the same result.
    pub fn mac(&self, purpose: &str, message: &[u8]) -> [u8; 32] {
        let sign = |key: &[u8], text: &[u8]| -> [u8; 32] {
            let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("any key length");
            mac.update(text);
            mac.finalize().into_bytes().into()
        };
        sign(
            &*Zeroizing::new(sign(&self.key[..], purpose.as_bytes())),
            message,
        )
    }
}

/// Read the key, or create it once. Another process may create it at the same
/// time, so a new key is written privately and then linked into place.
fn key(dir: &Path, file: &str) -> Result<Zeroizing<[u8; 32]>> {
    let path = dir.join(file);
    match read(&path) {
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) => {}
        result => return result,
    }
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            return Err(error).with_context(|| format!("create {}", dir.display()));
        }
        _ => {}
    }
    let mut key = Zeroizing::new([0; 32]);
    getrandom::fill(&mut key[..]).context("generate the key for saved passwords")?;
    let temp = dir.join(format!(".{file}.{}", Uuid::new_v4()));
    let written = write(&temp, &key[..]).and_then(|()| fs::hard_link(&temp, &path));
    let _ = fs::remove_file(&temp);
    match written {
        Ok(()) => {
            #[cfg(unix)]
            fs::File::open(dir)?.sync_all()?;
            tracing::info!(path = %path.display(), "created the key for saved passwords. Keep it in the backup");
            Ok(key)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => read(&path),
        Err(error) => Err(error).with_context(|| format!("create {}", path.display())),
    }
}

fn write(path: &Path, key: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(key)?;
    file.sync_all()
}

fn read(path: &Path) -> Result<Zeroizing<[u8; 32]>> {
    let link = fs::symlink_metadata(path)?;
    ensure!(link.is_file(), "{} must be a regular file", path.display());
    let mut file = fs::File::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata()?.permissions().mode();
        ensure!(
            mode & 0o077 == 0,
            "{} is readable by other users. Run chmod 600 on it",
            path.display()
        );
    }
    let mut key = Zeroizing::new([0; 32]);
    file.read_exact(&mut key[..])
        .with_context(|| format!("{} must hold 32 bytes", path.display()))?;
    ensure!(
        file.read(&mut [0])? == 0,
        "{} must hold 32 bytes",
        path.display()
    );
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "test.key";

    fn keys(key: [u8; 32]) -> Keys {
        Keys::new(Zeroizing::new(key), "keys/test.key".into())
    }

    #[test]
    fn opens_only_with_its_key_and_scope() {
        let keys_a = keys([7; 32]);
        let sealed = keys_a.seal(b"account one", b"token", "token").unwrap();
        let open = |keys: &Keys, scope: &[u8]| keys.open(scope, &sealed, "token");
        assert_eq!(*open(&keys_a, b"account one").unwrap(), b"token");
        assert!(open(&keys_a, b"account two").is_err());
        assert!(open(&keys([8; 32]), b"account one").is_err());
        assert_ne!(keys_a.seal(b"account one", b"token", "t").unwrap(), sealed);
        for broken in ["", "00", "no hex", &sealed[..sealed.len() - 2]] {
            assert!(keys_a.open(b"account one", broken, "token").is_err());
        }
        let error = open(&keys_a, b"other").unwrap_err().to_string();
        assert!(error.contains("keys/test.key") && !error.contains(&sealed));
    }

    /// Whoever saved this text must be able to open it in every later version.
    #[test]
    fn opens_an_earlier_text() {
        let sealed =
            "000102030405060708090a0b6ae48814787bd93a12d197f996d6355ca7d70d348a3f2e77c7521ea165";
        let plain = keys([7; 32]).open(&[1; 32], sealed, "earlier").unwrap();
        assert_eq!(*plain, b"reader\0secret");
    }

    #[test]
    fn a_signature_depends_on_the_key_the_purpose_and_the_message() {
        let first = keys([7; 32]).mac("one", b"text");
        assert_eq!(first, keys([7; 32]).mac("one", b"text"));
        assert_ne!(first, keys([8; 32]).mac("one", b"text"));
        assert_ne!(first, keys([7; 32]).mac("two", b"text"));
        assert_ne!(first, keys([7; 32]).mac("one", b"other"));
    }

    #[test]
    fn creates_one_private_key() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("keys");
        let first = key(&dir, KEY).unwrap();
        assert_eq!(*key(&dir, KEY).unwrap(), *first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&dir.join(KEY)), 0o600);
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_loose_or_damaged_keys() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("keys");
        key(&dir, KEY).unwrap();
        let path = dir.join(KEY);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            key(&dir, KEY)
                .unwrap_err()
                .to_string()
                .contains("chmod 600")
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&path, [1; 31]).unwrap();
        assert!(key(&dir, KEY).is_err());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(root.path(), &path).unwrap();
        assert!(key(&dir, KEY).is_err());
    }
}
