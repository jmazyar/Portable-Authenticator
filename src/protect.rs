//! Optional passwords for single accounts.
//!
//! A protected account keeps its setup link and recovery codes encrypted with a key from
//! its own password, inside the vault and in memory. Its name, issuer and code settings
//! stay readable so the card can be drawn. The decrypted secret is held only while its
//! code is on screen or one of its dialogs is open.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use slint::SharedString;
use zeroize::Zeroizing;

use crate::otp::{Account, Algorithm, Kind, RecoveryCode, Spec, random_bytes};
use crate::recovery::open_recovery;
use crate::vault::{self, VaultError};
use crate::{
    DialogKind, PasswordMode, activate, background, change_account, close_dialog, find_account,
    notice, open_account_dialog, open_dialog, show_secret, validate_new, window, with,
};

/// The encrypted setup link and recovery codes of a protected account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    salt: Vec<u8>,
    nonce: [u8; 12],
    data: Vec<u8>,
}

/// A key derived from an account password.
pub struct AccountKey {
    bytes: Zeroizing<[u8; 32]>,
    salt: Vec<u8>,
}

impl AccountKey {
    fn new(password: &str) -> Self {
        let salt = random_bytes::<16>().to_vec();
        Self {
            bytes: vault::derive(password, &salt, vault::ROUNDS),
            salt,
        }
    }
}

/// What a protected account stores in the vault.
#[derive(Serialize, Deserialize)]
pub struct LockedRecord {
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    issuer: String,
    kind: String,
    digits: u32,
    period: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    steam: bool,
    salt: String,
    nonce: String,
    data: String,
}

/// The encrypted part.
#[derive(Serialize, Deserialize)]
struct Payload {
    uri: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recovery: Vec<RecoveryCode>,
}

/// The vault record of a protected account, or `None` for an ordinary one.
pub fn record(account: &Account) -> Option<LockedRecord> {
    let sealed = account.locked.as_ref()?;
    Some(LockedRecord {
        name: account.name.clone(),
        issuer: account.issuer.clone(),
        kind: account.kind.as_str().to_owned(),
        digits: account.digits,
        period: account.period,
        steam: account.steam,
        salt: BASE64.encode(&sealed.salt),
        nonce: BASE64.encode(sealed.nonce),
        data: BASE64.encode(&sealed.data),
    })
}

/// Reads a protected account from its vault record. Id, favorite and the like are set by
/// the caller.
pub fn from_record(record: LockedRecord) -> Result<Account, VaultError> {
    let decode = |text: &str| BASE64.decode(text).map_err(|_| VaultError::Damaged);
    let nonce = decode(&record.nonce)?
        .try_into()
        .map_err(|_| VaultError::Damaged)?;
    let kind = match record.kind.as_str() {
        "hotp" => Kind::Hotp,
        "totp" => Kind::Totp,
        _ => return Err(VaultError::Damaged),
    };
    // Any valid key passes the checks; it is cleared right after.
    let mut account = Account::new(Spec {
        name: record.name,
        issuer: record.issuer,
        secret: "AAAAAAAA".into(),
        kind,
        digits: record.digits,
        period: record.period,
        steam: record.steam,
        ..Spec::default()
    })
    .map_err(|_| VaultError::Damaged)?;
    account.secret.clear();
    account.locked = Some(Sealed {
        salt: decode(&record.salt)?,
        nonce,
        data: decode(&record.data)?,
    });
    Ok(account)
}

fn seal(account: &Account, key: &AccountKey) -> Sealed {
    let payload = Payload {
        uri: account.to_uri(),
        recovery: account.recovery.clone(),
    };
    let plaintext =
        Zeroizing::new(serde_json::to_vec(&payload).expect("the payload is plain JSON"));
    let nonce = random_bytes::<12>();
    let cipher = Aes256Gcm::new_from_slice(key.bytes.as_ref()).expect("32-byte key");
    let data = cipher
        .encrypt(&Nonce::from(nonce), plaintext.as_slice())
        .expect("encryption of a small payload succeeds");
    Sealed {
        salt: key.salt.clone(),
        nonce,
        data,
    }
}

/// Encrypts `account`'s secret with `password` and returns the protected account, which
/// holds no secret in the clear. Runs the key derivation, so call it off the UI thread.
pub fn protect(account: &Account, password: &str) -> Account {
    let key = AccountKey::new(password);
    let mut locked = account.clone();
    locked.locked = Some(seal(account, &key));
    locked.secret.clear();
    locked.recovery.clear();
    locked.algorithm = Algorithm::Sha1;
    locked.counter = 0;
    locked.always_show = false;
    locked
}

/// Decrypts a protected account. Returns the account with its secret, and the key for
/// saving changes to it. Runs the key derivation, so call it off the UI thread.
pub fn unlock(account: &Account, password: &str) -> Result<(Account, AccountKey), VaultError> {
    let sealed = account.locked.as_ref().ok_or(VaultError::Damaged)?;
    let key = AccountKey {
        bytes: vault::derive(password, &sealed.salt, vault::ROUNDS),
        salt: sealed.salt.clone(),
    };
    Ok((unseal(account, sealed, &key)?, key))
}

/// Decrypts a protected account with a key that is already derived.
fn unseal(account: &Account, sealed: &Sealed, key: &AccountKey) -> Result<Account, VaultError> {
    let cipher = Aes256Gcm::new_from_slice(key.bytes.as_ref()).expect("32-byte key");
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(&Nonce::from(sealed.nonce), sealed.data.as_slice())
            .map_err(|_| VaultError::WrongPassword)?,
    );
    let payload: Payload = serde_json::from_slice(&plaintext).map_err(|_| VaultError::Damaged)?;
    let mut secret = Account::from_uri(&payload.uri).map_err(|_| VaultError::Damaged)?;
    secret.recovery = payload.recovery;
    Ok(with_secret(account, &secret))
}

/// `plain` with the secret settings of `secret`. Everything else stays as `plain` has it,
/// so renaming an account doesn't need its password.
fn with_secret(plain: &Account, secret: &Account) -> Account {
    let mut account = plain.clone();
    account.secret.clone_from(&secret.secret);
    account.kind = secret.kind;
    account.algorithm = secret.algorithm;
    account.digits = secret.digits;
    account.period = secret.period;
    account.counter = secret.counter;
    account.steam = secret.steam;
    account.recovery.clone_from(&secret.recovery);
    account
}

// Decrypted accounts -------------------------------------------------------------------

thread_local! {
    static OPENED: RefCell<HashMap<String, (Account, AccountKey)>> = RefCell::new(HashMap::new());
    static PURPOSE: RefCell<Option<(String, Then)>> = const { RefCell::new(None) };
}

/// The account as it can be shown: with its secret when it is protected and decrypted.
pub fn view(account: &Account) -> Cow<'_, Account> {
    if account.locked.is_none() {
        return Cow::Borrowed(account);
    }
    OPENED.with(|opened| match opened.borrow().get(&account.id) {
        Some((secret, _)) => Cow::Owned(with_secret(account, secret)),
        None => Cow::Borrowed(account),
    })
}

/// Whether a protected account is decrypted.
pub fn is_open(id: &str) -> bool {
    OPENED.with(|opened| opened.borrow().contains_key(id))
}

/// Changes an account, encrypting a protected account's secret again. Returns false when
/// the account is protected and not decrypted.
pub fn change(account: &mut Account, f: impl FnOnce(&mut Account)) -> bool {
    if account.locked.is_none() {
        f(account);
        return true;
    }
    OPENED.with(|opened| {
        let mut opened = opened.borrow_mut();
        let Some((secret, key)) = opened.get_mut(&account.id) else {
            return false;
        };
        let mut changed = with_secret(account, secret);
        f(&mut changed);
        account.locked = Some(seal(&changed, key));
        *secret = changed;
        true
    })
}

/// Brings the decrypted copies back to what `accounts` holds, after a change made with
/// `change` could not be saved.
pub fn undo_unsaved(accounts: &[Account]) {
    OPENED.with(|opened| {
        opened.borrow_mut().retain(|id, (secret, key)| {
            let restored = accounts
                .iter()
                .find(|a| &a.id == id)
                .and_then(|a| unseal(a, a.locked.as_ref()?, key).ok());
            match restored {
                Some(account) => {
                    *secret = account;
                    true
                }
                None => false,
            }
        });
    });
}

/// Forgets decrypted accounts, except those `keep` returns true for.
pub fn retain(keep: impl Fn(&str) -> bool) {
    OPENED.with(|opened| opened.borrow_mut().retain(|id, _| keep(id)));
}

pub fn clear() {
    OPENED.with(|opened| opened.borrow_mut().clear());
}

// Password dialog ----------------------------------------------------------------------

/// What happens once the account password is entered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Then {
    Reveal,
    Secret,
    Recovery,
    Edit,
    Set,
    Change,
    Remove,
}

/// Asks for the password first when `account` is protected and not decrypted, then does
/// `then`. Returns true when it asked.
pub fn needs_password(account: &Account, then: Then) -> bool {
    if account.locked.is_none() || is_open(&account.id) {
        return false;
    }
    ask(account, then);
    true
}

/// Handles the account menu's password actions, and the actions that need a protected
/// account's password. Returns true when the action was handled here.
pub fn account_action(account: &Account, action: &str) -> bool {
    let locked = account.locked.is_some();
    let then = match action {
        "set-password" if !locked => Then::Set,
        "change-password" if locked => Then::Change,
        "remove-password" if locked => Then::Remove,
        "edit" if locked => Then::Edit,
        "secret" if locked => Then::Secret,
        "recovery" if locked => Then::Recovery,
        // Not offered for protected accounts.
        "always-show" if locked => return true,
        _ => return false,
    };
    ask(account, then);
    true
}

fn ask(account: &Account, then: Then) {
    PURPOSE.with(|purpose| *purpose.borrow_mut() = Some((account.id.clone(), then)));
    let name = account.title();
    let (mode, title, detail, action) = match then {
        Then::Set => (
            PasswordMode::AccountSet,
            "Set account password".to_owned(),
            format!(
                "{name} will ask for this password before showing its codes, setup key or \
                 recovery codes. If you forget it, the account can't be recovered."
            ),
            "Set password",
        ),
        Then::Change => (
            PasswordMode::AccountChange,
            "Change account password".to_owned(),
            format!("Enter the current and new password for {name}."),
            "Update password",
        ),
        Then::Remove => (
            PasswordMode::AccountRemove,
            "Remove account password?".to_owned(),
            format!("{name} will show its codes without asking for a password."),
            "Remove password",
        ),
        Then::Reveal => unlock_texts(name, "Show code", "Show code"),
        Then::Secret => unlock_texts(name, "Show setup key", "Show key"),
        Then::Recovery => unlock_texts(name, "Recovery codes", "Open"),
        Then::Edit => unlock_texts(name, "Edit account", "Continue"),
    };
    let ui = window();
    ui.set_password_mode(mode);
    ui.set_password_title(title.into());
    ui.set_password_detail(detail.into());
    ui.set_password_action(action.into());
    open_dialog(DialogKind::Password);
}

fn unlock_texts(
    name: &str,
    title: &str,
    action: &'static str,
) -> (PasswordMode, String, String, &'static str) {
    (
        PasswordMode::AccountUnlock,
        title.to_owned(),
        format!("Enter the password for {name}."),
        action,
    )
}

/// Whether the password dialog in `mode` is for an account password.
pub fn handles(mode: PasswordMode) -> bool {
    matches!(
        mode,
        PasswordMode::AccountSet
            | PasswordMode::AccountChange
            | PasswordMode::AccountRemove
            | PasswordMode::AccountUnlock
    )
}

/// Replaces the account with the same id and saves the vault.
fn replace(account: Account) -> bool {
    // A decrypted copy may hold the old key.
    OPENED.with(|opened| opened.borrow_mut().remove(&account.id));
    with(|app| {
        app.revealed.remove(&account.id);
        app.counter_codes.remove(&account.id);
    });
    let id = account.id.clone();
    change_account(&id, |a| *a = account)
}

/// Submits the password dialog for an account password.
pub fn submit(current: String, new: String, confirm: String) {
    let ui = window();
    let Some((id, then)) = PURPOSE.with(|purpose| purpose.borrow().clone()) else {
        return close_dialog();
    };
    let Some(account) = find_account(&id) else {
        return close_dialog();
    };
    let check = match then {
        Then::Set => validate_new(&new, &confirm),
        _ if current.is_empty() => Err("Enter the account password."),
        Then::Change => validate_new(&new, &confirm),
        _ => Ok(()),
    };
    if let Err(message) = check {
        ui.set_dialog_error(message.into());
        return;
    }
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog_busy(true);
    background(
        move || match then {
            Then::Set => Ok((protect(&account, &new), None)),
            Then::Change => unlock(&account, &current).map(|(a, _)| (protect(&a, &new), None)),
            Then::Remove => unlock(&account, &current).map(|(mut a, _)| {
                a.locked = None;
                (a, None)
            }),
            _ => unlock(&account, &current).map(|(a, key)| (a, Some(key))),
        },
        move |result| {
            let ui = window();
            ui.set_dialog_busy(false);
            let (account, key) = match result {
                Ok(result) => result,
                Err(VaultError::WrongPassword) => {
                    return ui.set_dialog_error(
                        if then == Then::Change {
                            "The current password is incorrect."
                        } else {
                            "The password is incorrect."
                        }
                        .into(),
                    );
                }
                Err(error) => return ui.set_dialog_error(error.message(false).into()),
            };
            close_dialog();
            // Don't keep a decrypted account if the vault was locked in the meantime.
            if find_account(&id).is_none() {
                return;
            }
            if let Some(key) = key {
                let secret = account.clone();
                OPENED.with(|opened| opened.borrow_mut().insert(id.clone(), (secret, key)));
            }
            match then {
                Then::Set | Then::Change | Then::Remove => {
                    if replace(account) {
                        notice(match then {
                            Then::Set => "Account password set",
                            Then::Change => "Account password updated",
                            _ => "Account password removed",
                        });
                    }
                }
                Then::Reveal => activate(&id),
                Then::Secret => {
                    with(|app| app.editing = Some(id.clone()));
                    show_secret(&id);
                }
                Then::Recovery => open_recovery(&account),
                Then::Edit => open_account_dialog(Some(&account)),
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> Account {
        let mut account = Account::new(Spec {
            name: "alice@example.com".into(),
            issuer: "Example".into(),
            secret: "JBSWY3DPEHPK3PXP".into(),
            kind: Kind::Hotp,
            algorithm: Algorithm::Sha256,
            digits: 8,
            counter: 5,
            ..Spec::default()
        })
        .unwrap();
        account.favorite = true;
        account.recovery = vec![RecoveryCode {
            code: "a1b2c-3d4e5".into(),
            used: false,
        }];
        account
    }

    #[test]
    fn protects_and_unlocks_an_account() {
        let original = account();
        let locked = protect(&original, "account password");
        assert!(locked.secret.is_empty() && locked.recovery.is_empty());
        assert_eq!(locked.title(), "Example");
        assert_eq!((locked.kind, locked.digits), (Kind::Hotp, 8));

        assert!(matches!(
            unlock(&locked, "wrong"),
            Err(VaultError::WrongPassword)
        ));
        let (opened, key) = unlock(&locked, "account password").unwrap();
        let mut expected = original.clone();
        expected.locked = locked.locked.clone();
        assert_eq!(opened, expected);
        assert_eq!(opened.code(0), original.code(0));

        // Changes are encrypted again with the same key.
        let mut changed = locked.clone();
        OPENED.with(|o| o.borrow_mut().insert(changed.id.clone(), (opened, key)));
        assert!(change(&mut changed, |a| a.counter += 1));
        assert_ne!(changed.locked, locked.locked);
        assert_eq!(view(&changed).counter, 6);
        // A change that could not be saved is undone.
        let mut unsaved = changed.clone();
        assert!(change(&mut unsaved, |a| a.counter += 1));
        assert_eq!(view(&changed).counter, 7);
        undo_unsaved(std::slice::from_ref(&changed));
        assert_eq!(view(&changed).counter, 6);
        clear();
        assert_eq!(view(&changed).counter, 0);
        assert!(!change(&mut changed, |a| a.counter += 1));
        assert_eq!(unlock(&changed, "account password").unwrap().0.counter, 6);
    }

    #[test]
    fn round_trips_the_record() {
        let locked = protect(&account(), "account password");
        let text = serde_json::to_string(&record(&locked).unwrap()).unwrap();
        assert!(!text.contains("JBSWY3DP") && !text.contains("a1b2c"));
        let mut read = from_record(serde_json::from_str(&text).unwrap()).unwrap();
        read.id.clone_from(&locked.id);
        read.favorite = locked.favorite;
        assert_eq!(read, locked);
        assert!(record(&account()).is_none());
    }
}
