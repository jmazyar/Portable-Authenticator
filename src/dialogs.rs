//! The dialogs: adding and editing accounts, setup keys, passwords and confirmations.

use crate::graphics::qr_image;
use crate::*;

/// Shows an account's setup key, its setup link, and a QR code to scan with another
/// authenticator.
pub(crate) fn show_secret(id: &str) {
    let Some(account) = find_account(id) else {
        return close_dialog();
    };
    let account = protect::view(&account);
    let link = account.to_uri();
    let ui = window();
    ui.set_secret_account(account.title().into());
    ui.set_secret_key(group_key(&account.secret).into());
    ui.set_secret_link(link.as_str().into());
    ui.set_secret_qr(qr_image(&link).unwrap_or_default());
    open_dialog(DialogKind::Secret);
}

/// Groups a Base32 key in fours for reading and typing.
pub(crate) fn group_key(secret: &str) -> String {
    secret
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn confirm(title: &str, detail: &str, action: &str, pending: Pending) {
    with(|app| app.pending = Some(pending));
    let ui = window();
    ui.set_confirm_title(title.into());
    ui.set_confirm_detail(detail.into());
    ui.set_confirm_action(action.into());
    open_dialog(DialogKind::Confirm);
}

pub(crate) fn open_account_dialog(editing: Option<&Account>) {
    with(|app| app.editing = editing.map(|a| a.id.clone()));
    let ui = window();
    ui.set_account_editing(editing.is_some());
    ui.set_account_key(SharedString::new());
    ui.set_account_name(editing.map(|a| a.name.as_str()).unwrap_or_default().into());
    ui.set_account_issuer(
        editing
            .map(|a| a.issuer.as_str())
            .unwrap_or_default()
            .into(),
    );
    ui.set_account_advanced(false);
    // Editing shows a counter-based account's counter, to bring it back in step.
    let counter = editing.filter(|a| a.kind == Kind::Hotp);
    ui.set_account_kind(i32::from(counter.is_some()));
    ui.set_account_algorithm(0);
    ui.set_account_digits(0);
    ui.set_account_period("30".into());
    let current = counter.map_or(0, |a| protect::view(a).counter);
    ui.set_account_counter(current.to_string().into());
    ui.set_account_counter_locked(counter.is_some_and(|a| !counter_readable(a)));
    open_dialog(DialogKind::Account);
}

/// Whether an account's counter can be read and changed: it has no password of its own,
/// or that password was entered.
fn counter_readable(account: &Account) -> bool {
    account.locked.is_none() || protect::is_open(&account.id)
}

/// The counter typed in the edit dialog, when it differs from the account's. `None`
/// leaves the counter as it is, as for time-based accounts and counters that can't be read.
pub(crate) fn edited_counter(account: &Account, text: &str) -> Result<Option<u64>, &'static str> {
    if account.kind != Kind::Hotp || !counter_readable(account) {
        return Ok(None);
    }
    let counter = match text.trim().parse::<u64>() {
        Ok(counter) if counter <= MAX_COUNTER => counter,
        Ok(_) => return Err("The counter is too large."),
        Err(_) => return Err("Enter the counter as a whole number, such as 0 or 12."),
    };
    let current = protect::view(account).counter;
    Ok((counter != current).then_some(counter))
}

/// Ends the add-account dialog with the accounts that were read, or shows what went wrong.
fn finish_import(result: Result<imports::Imported, String>) {
    match result {
        Ok(accounts) => {
            close_dialog();
            merge(accounts);
        }
        Err(message) => {
            let ui = window();
            ui.set_account_preview(SharedString::new());
            ui.set_dialog_error(message.into());
        }
    }
}

pub(crate) fn save_account() {
    let ui = window();
    if ui.get_dialog_busy() {
        return;
    }
    if let Some(id) = with(|app| app.editing.clone()) {
        let name = ui.get_account_name().trim().to_owned();
        let issuer = ui.get_account_issuer().trim().to_owned();
        if name.is_empty() {
            ui.set_dialog_error("Enter an account name.".into());
            return;
        }
        let Some(account) = find_account(&id) else {
            return close_dialog();
        };
        let counter = match edited_counter(&account, &ui.get_account_counter()) {
            Ok(counter) => counter,
            Err(message) => {
                ui.set_dialog_error(message.into());
                return;
            }
        };
        if counter.is_some() {
            // A code generated for the old counter no longer applies.
            with(|app| {
                app.counter_codes.remove(&id);
                app.revealed.remove(&id);
            });
        }
        // Change the account while its decrypted copy is still held for the dialog.
        change_account(&id, |account| {
            account.name = name;
            account.issuer = issuer;
            if let Some(counter) = counter {
                // A protected account's counter is in its encrypted part.
                protect::change(account, |a| a.counter = counter);
            }
        });
        close_dialog();
        return;
    }
    let key = ui.get_account_key();
    match imports::web_address(&key) {
        Some(Ok(url)) => download_qr(url.to_owned(), false),
        Some(Err(error)) => finish_import(Err(error.0)),
        None => finish_import(read_account_fields(&ui).map_err(|e| e.0)),
    }
}

/// Reads the accounts entered in the add-account dialog, without adding them.
pub(crate) fn read_account_fields(ui: &AppWindow) -> otp::Result<imports::Imported> {
    let key = ui.get_account_key().to_string();
    if key.trim().to_lowercase().starts_with("otpauth") {
        imports::read_setup_links(&key)
    } else if key.trim().starts_with("data:image/") {
        read_data_image(key.trim())
    } else {
        let kind = if ui.get_account_kind() == 1 {
            Kind::Hotp
        } else {
            Kind::Totp
        };
        Account::new(Spec {
            name: ui.get_account_name().into(),
            issuer: ui.get_account_issuer().into(),
            secret: key,
            kind,
            algorithm: Algorithm::ALL[ui.get_account_algorithm().clamp(0, 2) as usize],
            digits: 6 + ui.get_account_digits().clamp(0, 3) as u32,
            period: match kind {
                Kind::Totp => ui.get_account_period().trim().parse().unwrap_or(0),
                Kind::Hotp => 30,
            },
            counter: match kind {
                Kind::Hotp => ui.get_account_counter().trim().parse().unwrap_or(u64::MAX),
                Kind::Totp => 0,
            },
            ..Spec::default()
        })
        .map(|a| vec![a].into())
    }
}

/// Checks the add-account dialog's key and shows its code, without adding anything or
/// advancing a counter.
pub(crate) fn verify_account() {
    let ui = window();
    if ui.get_dialog_busy() {
        return;
    }
    let key = ui.get_account_key();
    match imports::web_address(&key) {
        Some(Ok(url)) => download_qr(url.to_owned(), true),
        Some(Err(error)) => show_verified(Err(error.0)),
        None => show_verified(read_account_fields(&ui).map_err(|e| e.0)),
    }
}

pub(crate) fn show_verified(result: Result<imports::Imported, String>) {
    let ui = window();
    match result {
        Ok(accounts) => {
            ui.set_dialog_error(SharedString::new());
            ui.set_account_preview(imports::preview(&accounts.accounts, unix_now()).into());
        }
        Err(error) => {
            ui.set_account_preview(SharedString::new());
            ui.set_dialog_error(error.into());
        }
    }
}

/// Downloads a QR image from an `https://` address typed as the key, then adds its
/// accounts, or only shows their code when `verify` is set.
pub(crate) fn download_qr(url: String, verify: bool) {
    let ui = window();
    ui.set_dialog_busy(true);
    ui.set_dialog_error(SharedString::new());
    ui.set_account_preview(SharedString::new());
    background(
        move || imports::download_qr(&url),
        move |result| {
            let ui = window();
            // The dialog may have been closed during the download.
            if !ui.get_dialog_busy() || ui.get_dialog() != DialogKind::Account {
                return;
            }
            ui.set_dialog_busy(false);
            if verify {
                show_verified(result);
            } else {
                finish_import(result);
            }
        },
    );
}

/// Reads a QR code pasted as a `data:image/...;base64,...` address.
pub(crate) fn read_data_image(address: &str) -> otp::Result<imports::Imported> {
    use base64::Engine;
    let data = address
        .split_once(";base64,")
        .and_then(|(_, data)| {
            base64::engine::general_purpose::STANDARD
                .decode(data.split_whitespace().collect::<String>())
                .ok()
        })
        .ok_or("Paste the whole image address, ending in base64 data.")?;
    imports::read_setup_links(&imports::read_qr_image(&data)?)
}

pub(crate) fn read_qr_image() {
    let Some(path) = file_dialog("Import QR image")
        .add_filter("QR images", &["png", "jpg", "jpeg", "webp", "bmp"])
        .pick_file()
    else {
        return;
    };
    let ui = window();
    ui.set_dialog_busy(true);
    ui.set_dialog_error(SharedString::new());
    background(
        move || {
            let bytes = read_limited(
                &path,
                16 * 1024 * 1024,
                "Choose an image under 16 MB.",
                "Could not open that image.",
            )?;
            let link = imports::read_qr_image(&bytes).map_err(|e| e.0)?;
            imports::read_setup_links(&link).map_err(|e| e.0)
        },
        |result| {
            window().set_dialog_busy(false);
            finish_import(result);
        },
    );
}

/// Lets the person select the area of the screen that shows a QR code, and reads it.
pub(crate) fn scan_screen() {
    let ui = window();
    ui.set_scanning(true);
    ui.set_dialog_error(SharedString::new());
    SCAN_CANCELLED.store(false, Ordering::Relaxed);
    if capture::HIDES_WINDOW {
        ui.window().set_minimized(true);
    }
    background(
        || {
            let image = capture::capture_area(&SCAN_CANCELLED)?;
            let link = imports::read_qr(image).map_err(|e| e.0)?;
            imports::read_setup_links(&link).map_err(|e| e.0)
        },
        |result| {
            if capture::HIDES_WINDOW {
                raise_window();
            }
            let ui = window();
            ui.set_scanning(false);
            // The dialog may have been closed while the snip was being taken.
            if SCAN_CANCELLED.load(Ordering::Relaxed) || ui.get_dialog() != DialogKind::Account {
                return;
            }
            finish_import(result);
        },
    );
}

pub(crate) fn validate_new(password: &str, confirm: &str) -> Result<(), &'static str> {
    if password.is_empty() {
        Err("Enter your password.")
    } else if password.chars().count() < 8 {
        Err("Use at least eight characters.")
    } else if password != confirm {
        Err("The passwords do not match.")
    } else {
        Ok(())
    }
}

pub(crate) fn submit_dialog_password(current: String, new: String, confirm: String) {
    let ui = window();
    if ui.get_dialog_busy() {
        return;
    }
    let mode = ui.get_password_mode();
    if protect::handles(mode) {
        return protect::submit(current, new, confirm);
    }
    let check = match mode {
        PasswordMode::Set => validate_new(&new, &confirm),
        PasswordMode::Change if current.is_empty() => Err("Enter your password."),
        PasswordMode::Change => validate_new(&new, &confirm),
        _ if current.is_empty() => Err("Enter your password."),
        _ => Ok(()),
    };
    if let Err(message) = check {
        ui.set_dialog_error(message.into());
        return;
    }
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog_busy(true);

    if mode == PasswordMode::Backup {
        let data = with(|app| app.backup.clone()).unwrap_or_default();
        background(
            move || vault::decrypt(&data, &current),
            |result| {
                window().set_dialog_busy(false);
                match result {
                    Ok((accounts, _)) => {
                        close_dialog();
                        merge(from_backup(accounts));
                    }
                    Err(error) => window().set_dialog_error(error.message(true).into()),
                }
            },
        );
        return;
    }

    let data = match with(|app| app.vault.as_ref().map(Vault::read)) {
        Some(Ok(data)) => data,
        _ => {
            ui.set_dialog_busy(false);
            ui.set_dialog_error(VaultError::Io.message(false).into());
            return;
        }
    };

    if mode == PasswordMode::Reveal {
        background(
            move || vault::decrypt(&data, &current).map(drop),
            |result| {
                let ui = window();
                ui.set_dialog_busy(false);
                match result {
                    Ok(()) => match with(|app| app.editing.clone()) {
                        Some(id) => show_secret(&id),
                        None => close_dialog(),
                    },
                    Err(VaultError::WrongPassword) => {
                        ui.set_dialog_error("The password is incorrect.".into())
                    }
                    Err(error) => ui.set_dialog_error(error.message(false).into()),
                }
            },
        );
        return;
    }

    background(
        move || {
            if mode != PasswordMode::Set {
                vault::decrypt(&data, &current)?;
            }
            Ok(Key::new(if mode == PasswordMode::Remove {
                ""
            } else {
                &new
            }))
        },
        move |result: Result<Key, VaultError>| {
            let ui = window();
            ui.set_dialog_busy(false);
            let key = match result {
                Ok(key) => key,
                Err(VaultError::WrongPassword) => {
                    ui.set_dialog_error(
                        if mode == PasswordMode::Change {
                            "The current password is incorrect."
                        } else {
                            "The password is incorrect."
                        }
                        .into(),
                    );
                    return;
                }
                Err(error) => return ui.set_dialog_error(error.message(false).into()),
            };
            let stored = with(|app| {
                // Locking empties the list of accounts, which must never be saved.
                let vault = app.vault.as_mut().filter(|v| v.is_unlocked())?;
                Some(vault.store(&app.accounts, key))
            });
            if !matches!(stored, Some(Ok(()))) {
                ui.set_dialog_error("Could not change the vault password.".into());
                return;
            }
            close_dialog();
            ui.set_protected(mode != PasswordMode::Remove);
            notice(match mode {
                PasswordMode::Set => "Vault password set",
                PasswordMode::Remove => "Vault password removed",
                _ => "Vault password updated",
            });
        },
    );
}

pub(crate) fn confirm_accepted() {
    let Some(pending) = with(|app| app.pending.take()) else {
        return close_dialog();
    };
    match pending {
        Pending::CreateWithoutPassword => create_without_password(),
        Pending::ExportLinks => {
            close_dialog();
            export_links();
        }
        Pending::Remove(id) => {
            close_dialog();
            let accounts = with(|app| {
                app.accounts
                    .iter()
                    .filter(|a| a.id != id)
                    .cloned()
                    .collect()
            });
            save(accounts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(kind: Kind) -> Account {
        Account::new(Spec {
            name: "alex".into(),
            secret: "JBSWY3DP".into(),
            kind,
            counter: 7,
            ..Spec::default()
        })
        .unwrap()
    }

    #[test]
    fn reads_an_edited_counter() {
        let hotp = account(Kind::Hotp);
        assert_eq!(edited_counter(&hotp, "7"), Ok(None));
        assert_eq!(edited_counter(&hotp, " 12 "), Ok(Some(12)));
        assert_eq!(edited_counter(&hotp, "0"), Ok(Some(0)));
        assert_eq!(
            edited_counter(&hotp, &MAX_COUNTER.to_string()),
            Ok(Some(MAX_COUNTER))
        );
        for bad in ["", "-1", "1.5", "abc", "18446744073709551616"] {
            assert!(edited_counter(&hotp, bad).is_err(), "{bad}");
        }
        assert!(edited_counter(&hotp, &(MAX_COUNTER + 1).to_string()).is_err());
        // Time-based accounts have no counter to change.
        assert_eq!(edited_counter(&account(Kind::Totp), "12"), Ok(None));
        // A protected account's counter can't be changed without its password.
        let locked = protect::protect(&hotp, "account password");
        assert_eq!(edited_counter(&locked, "12"), Ok(None));
    }
}
