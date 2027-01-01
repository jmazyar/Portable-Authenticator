//! The encrypted vault file.
//!
//! The file is a JSON envelope around AES-256-GCM ciphertext. The key comes from the
//! password through PBKDF2-HMAC-SHA256. A vault without a password is encrypted with an
//! empty password and a single round, since stretching an empty password protects nothing.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::otp::{Account, RecoveryCode, random_bytes};
use crate::protect;

pub(crate) const ROUNDS: u32 = 600_000;
const OPEN_ROUNDS: u32 = 1;

#[derive(Debug)]
pub enum VaultError {
    WrongPassword,
    Damaged,
    Unsupported,
    Io,
}

impl VaultError {
    pub fn message(&self, backup: bool) -> &'static str {
        match (self, backup) {
            (Self::WrongPassword, false) => "Incorrect password or damaged vault.",
            (Self::WrongPassword, true) => "Incorrect password or damaged backup.",
            (Self::Damaged, false) => "The vault file is damaged.",
            (Self::Damaged, true) => "Could not read this vault backup.",
            (Self::Unsupported, _) => "Unsupported vault version.",
            (Self::Io, _) => "Could not access the vault. Check the file and try again.",
        }
    }
}

impl From<io::Error> for VaultError {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

/// A derived encryption key together with the settings it was derived with.
pub struct Key {
    bytes: Zeroizing<[u8; 32]>,
    salt: Vec<u8>,
    rounds: u32,
    protected: bool,
}

impl Key {
    /// Derives a new key with a fresh salt. An empty password means no protection.
    pub fn new(password: &str) -> Self {
        let protected = !password.is_empty();
        let rounds = if protected { ROUNDS } else { OPEN_ROUNDS };
        let salt = random_bytes::<16>().to_vec();
        Self {
            bytes: derive(password, &salt, rounds),
            salt,
            rounds,
            protected,
        }
    }

    pub fn protected(&self) -> bool {
        self.protected
    }
}

pub(crate) fn derive(password: &str, salt: &[u8], rounds: u32) -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, rounds, key.as_mut());
    key
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    /// Empty for an account with its own password, whose link is in `locked`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    locked: Option<protect::LockedRecord>,
    favorite: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recovery: Vec<RecoveryCode>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    always_show: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    icon: String,
}

/// Whether vault or backup text opens without a password.
pub fn opens_without_password(data: &str) -> bool {
    serde_json::from_str::<Map<String, Value>>(data)
        .is_ok_and(|envelope| envelope.get("protected") == Some(&Value::Bool(false)))
}

/// Decrypts vault or backup text. Runs the key derivation, so call it off the UI thread.
pub fn decrypt(data: &str, password: &str) -> Result<(Vec<Account>, Key), VaultError> {
    let envelope: Map<String, Value> =
        serde_json::from_str(data).map_err(|_| VaultError::Damaged)?;
    if envelope.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(VaultError::Unsupported);
    }
    let read = |field: &str| -> Result<Vec<u8>, VaultError> {
        let text = envelope
            .get(field)
            .and_then(Value::as_str)
            .ok_or(VaultError::Damaged)?;
        BASE64.decode(text).map_err(|_| VaultError::Damaged)
    };
    let salt = read("salt")?;
    let protected = envelope.get("protected") != Some(&Value::Bool(false));
    // Only a vault without a password may use fewer rounds.
    let rounds = match envelope.get("rounds").and_then(Value::as_u64) {
        Some(n) if !protected && (1..=u64::from(ROUNDS)).contains(&n) => n as u32,
        _ => ROUNDS,
    };
    let nonce = read("nonce")?;
    let nonce = Nonce::try_from(nonce.as_slice()).map_err(|_| VaultError::Damaged)?;
    let mut sealed = read("data")?;
    sealed.extend(read("tag")?);

    let key = Key {
        bytes: derive(password, &salt, rounds),
        salt,
        rounds,
        protected,
    };
    let cipher = Aes256Gcm::new_from_slice(key.bytes.as_ref()).expect("32-byte key");
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(&nonce, sealed.as_slice())
            .map_err(|_| VaultError::WrongPassword)?,
    );
    let records: Vec<Record> =
        serde_json::from_slice(&plaintext).map_err(|_| VaultError::Damaged)?;
    let accounts = records
        .into_iter()
        .map(|record| {
            let mut account = match record.locked {
                Some(locked) => protect::from_record(locked)?,
                None => Account::from_uri(&record.uri).map_err(|_| VaultError::Damaged)?,
            };
            account.id = record.id;
            account.favorite = record.favorite;
            account.recovery = record.recovery;
            account.always_show = record.always_show;
            account.icon = record.icon;
            Ok(account)
        })
        .collect::<Result<_, VaultError>>()?;
    Ok((accounts, key))
}

/// The vault file, held open with an exclusive lock so only one app instance uses it.
pub struct Vault {
    path: PathBuf,
    _lock: File,
    key: Option<Key>,
}

impl Vault {
    /// Locks the vault at `path`, creating its folder if needed.
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Windows only locks a file opened for reading or writing; append-only is refused.
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(sibling(path, ".lock"))?;
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => io::Error::other("The vault is in use."),
            fs::TryLockError::Error(error) => error,
        })?;
        Ok(Self {
            path: path.to_owned(),
            _lock: lock,
            key: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    pub fn read(&self) -> io::Result<String> {
        fs::read_to_string(&self.path)
    }

    pub fn is_protected(&self) -> bool {
        self.key.as_ref().is_none_or(Key::protected)
    }

    pub fn is_unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// Forgets the key, so the vault needs its password again.
    pub fn lock(&mut self) {
        self.key = None;
    }

    /// Creates the vault file without accounts. Fails when there is a file already, so a
    /// vault that was copied or synced here in the meantime is never overwritten.
    pub fn create(&mut self, key: Key) -> io::Result<()> {
        if self.path.try_exists()? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.store(&[], key)
    }

    /// Writes `accounts` with `key` and keeps the key for later saves.
    pub fn store(&mut self, accounts: &[Account], key: Key) -> io::Result<()> {
        write(&self.path, accounts, &key)?;
        self.key = Some(key);
        Ok(())
    }

    /// Keeps the key of a vault that was just decrypted.
    pub fn unlocked(&mut self, key: Key) {
        self.key = Some(key);
    }

    pub fn save(&self, accounts: &[Account]) -> io::Result<()> {
        let key = self
            .key
            .as_ref()
            .ok_or_else(|| io::Error::other("The vault is locked."))?;
        write(&self.path, accounts, key)
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Whether `candidate` is the vault file or one of its working files.
pub fn is_vault_file(vault: &Path, candidate: &Path) -> bool {
    let same = |a: &Path, b: &Path| {
        a == b
            || match (fs::canonicalize(a), fs::canonicalize(b)) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            }
    };
    same(vault, candidate)
        || same(&sibling(vault, ".lock"), candidate)
        || same(&sibling(vault, ".tmp"), candidate)
}

fn write(path: &Path, accounts: &[Account], key: &Key) -> io::Result<()> {
    let records: Vec<Record> = accounts
        .iter()
        .map(|a| Record {
            id: a.id.clone(),
            uri: if a.locked.is_some() {
                String::new()
            } else {
                a.to_uri()
            },
            locked: protect::record(a),
            favorite: a.favorite,
            recovery: a.recovery.clone(),
            always_show: a.always_show,
            icon: a.icon.clone(),
        })
        .collect();
    let plaintext = Zeroizing::new(serde_json::to_vec(&records)?);
    let nonce = random_bytes::<12>();
    let cipher = Aes256Gcm::new_from_slice(key.bytes.as_ref()).expect("32-byte key");
    let mut sealed = cipher
        .encrypt(&Nonce::from(nonce), plaintext.as_slice())
        .map_err(|_| io::Error::other("Encryption failed."))?;
    let tag = sealed.split_off(sealed.len() - 16);
    let mut envelope = json!({
        "version": 1,
        "salt": BASE64.encode(&key.salt),
        "nonce": BASE64.encode(nonce),
        "tag": BASE64.encode(tag),
        "data": BASE64.encode(sealed),
    });
    if !key.protected {
        envelope["protected"] = Value::Bool(false);
        envelope["rounds"] = Value::from(key.rounds);
    }
    // Written beside the vault as `.tmp` first, the name `is_vault_file` checks for.
    crate::files::write_atomic(path, serde_json::to_string(&envelope)?.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::otp::{Kind, Spec};

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "authenticator-test-{}",
            BASE64.encode(random_bytes::<6>()).replace('/', "_")
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_the_stored_vault_format() {
        let (accounts, key) = decrypt(
            include_str!("../assets/tests/protected.vault"),
            "correct horse",
        )
        .unwrap();
        assert!(key.protected());
        assert_eq!(accounts.len(), 3);
        assert_eq!(accounts[0].issuer, "Example Co");
        assert_eq!((accounts[1].kind, accounts[1].counter), (Kind::Hotp, 7));
        assert!(accounts[1].favorite);
        assert_eq!(accounts[2].code(1_700_000_000), "22560896");
        assert!(matches!(
            decrypt(include_str!("../assets/tests/protected.vault"), "wrong"),
            Err(VaultError::WrongPassword)
        ));

        let open = include_str!("../assets/tests/open.vault");
        assert!(opens_without_password(open));
        let (accounts, key) = decrypt(open, "").unwrap();
        assert!(!key.protected());
        assert_eq!(key.rounds, OPEN_ROUNDS);
        assert_eq!(accounts[0].code(1_700_000_000), "324550");
    }

    #[test]
    fn stores_rotates_and_removes_passwords() {
        let dir = temp_dir();
        let path = dir.join("test.vault");
        let mut vault = Vault::open(&path).unwrap();
        assert!(!vault.exists());
        assert!(
            Vault::open(&path).is_err(),
            "a second instance must not open the vault"
        );

        let mut account = Account::new(Spec {
            name: "Private account".into(),
            secret: "JBSWY3DP".into(),
            kind: Kind::Hotp,
            counter: 7,
            ..Spec::default()
        })
        .unwrap();
        account.favorite = true;
        account.icon = "aWNvbg==".into();
        account.recovery = vec![
            RecoveryCode {
                code: "a1b2c-3d4e5".into(),
                used: false,
            },
            RecoveryCode {
                code: "f6a7b-8c9d0".into(),
                used: true,
            },
        ];
        vault.create(Key::new("old password")).unwrap();
        assert!(
            vault.create(Key::new("")).is_err(),
            "a vault that is there is never replaced by an empty one"
        );
        vault.save(std::slice::from_ref(&account)).unwrap();
        let data = vault.read().unwrap();
        assert!(!data.contains(&account.secret));
        assert!(
            !data.contains("a1b2c-3d4e5"),
            "recovery codes are encrypted too"
        );
        assert!(!opens_without_password(&data));
        let (restored, _) = decrypt(&data, "old password").unwrap();
        assert_eq!(restored, vec![account.clone()]);

        vault.store(&restored, Key::new("")).unwrap();
        assert!(!vault.is_protected());
        let data = vault.read().unwrap();
        assert!(opens_without_password(&data));
        let (restored, key) = decrypt(&data, "").unwrap();
        assert_eq!(restored, vec![account.clone()]);
        assert_eq!(key.rounds, OPEN_ROUNDS);

        vault.store(&restored, Key::new("new password")).unwrap();
        let data = vault.read().unwrap();
        assert!(matches!(decrypt(&data, ""), Err(VaultError::WrongPassword)));
        assert!(matches!(
            decrypt(&data, "old password"),
            Err(VaultError::WrongPassword)
        ));
        assert_eq!(decrypt(&data, "new password").unwrap().0[0].counter, 7);

        assert!(!dir.join("test.vault.tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "only the owner can read the vault");
        }
        assert!(is_vault_file(&path, &dir.join("test.vault.lock")));
        assert!(is_vault_file(&path, &dir.join("test.vault.tmp")));
        assert!(!is_vault_file(&path, &dir.join("backup.vault")));
        drop(vault);
        assert!(Vault::open(&path).is_ok(), "closing releases the lock");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_account_passwords_encrypted_in_the_vault() {
        let dir = temp_dir();
        let path = dir.join("test.vault");
        let mut vault = Vault::open(&path).unwrap();
        let mut plain = Account::new(Spec {
            name: "Plain".into(),
            secret: "JBSWY3DP".into(),
            ..Spec::default()
        })
        .unwrap();
        plain.always_show = true;
        let mut secret = Account::new(Spec {
            name: "Locked".into(),
            issuer: "Bank".into(),
            secret: "GEZDGNBVGY3TQOJQ".into(),
            ..Spec::default()
        })
        .unwrap();
        secret.recovery = vec![RecoveryCode {
            code: "f6a7b-8c9d0".into(),
            used: false,
        }];
        let mut locked = protect::protect(&secret, "account password");
        locked.favorite = true;
        let accounts = vec![plain, locked];
        vault.store(&accounts, Key::new("")).unwrap();

        let data = vault.read().unwrap();
        let (restored, _) = decrypt(&data, "").unwrap();
        assert_eq!(restored, accounts);
        let held = format!("{:?}", restored[1]);
        assert!(!held.contains("GEZDGNBV"), "the secret stays encrypted");
        assert!(restored[1].recovery.is_empty());
        let (opened, _) = protect::unlock(&restored[1], "account password").unwrap();
        assert_eq!(opened.secret, secret.secret);
        assert_eq!(opened.recovery, secret.recovery);
        assert!(opened.favorite);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_damaged_envelopes() {
        assert!(matches!(decrypt("nope", ""), Err(VaultError::Damaged)));
        assert!(matches!(
            decrypt(r#"{"version":2}"#, ""),
            Err(VaultError::Unsupported)
        ));
        assert!(matches!(
            decrypt(r#"{"version":1,"salt":"!"}"#, ""),
            Err(VaultError::Damaged)
        ));
    }
}
