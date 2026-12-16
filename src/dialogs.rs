//! The dialogs: adding and editing accounts, setup keys, passwords and confirmations.

use crate::graphics::qr_image;
use crate::*;

/// Shows an account's setup key, its setup link, and a QR code to scan with another
/// authenticator.
pub(crate) fn show_secret(id: &str) {
    let found = with(|app| {
        let account = app.accounts.iter().find(|a| a.id == id)?;
        Some(protect::view(account).into_owned())
    });
    let Some(account) = found else {
        return close_dialog();
    };
    let link = account.to_uri();
    let ui = window();
    ui.set_secret_account(account.title().into());
    ui.set_secret_key(group_key(&account.secret).into());
    ui.set_secret_link(link.as_str().into());
    ui.set_secret_qr(qr_image(&link).unwrap_or_default());
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog_busy(false);
    ui.set_dialog(DialogKind::Secret);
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
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog(DialogKind::Confirm);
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
    ui.set_account_kind(0);
    ui.set_account_algorithm(0);
    ui.set_account_digits(0);
    ui.set_account_period("30".into());
    ui.set_account_counter("0".into());
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog_busy(false);
    ui.set_dialog(DialogKind::Account);
}

pub(crate) fn save_account() {
    let ui = window();
    if ui.get_dialog_busy() {
        return;
    }
    let editing = with(|app| app.editing.clone());
    let result = if let Some(id) = editing {
        let name = ui.get_account_name().trim().to_owned();
        let issuer = ui.get_account_issuer().trim().to_owned();
        if name.is_empty() {
            Err("Enter an account name.".into())
        } else {
            let accounts = with(|app| {
                app.accounts
                    .iter()
                    .map(|a| {
                        let mut a = a.clone();
                        if a.id == id {
                            a.name.clone_from(&name);
                            a.issuer.clone_from(&issuer);
                        }
                        a
                    })
                    .collect()
            });
            close_dialog();
            save(accounts);
            return;
        }
    } else {
        let key = ui.get_account_key();
        match imports::web_address(&key) {
            Some(Ok(url)) => return download_qr(url.to_owned(), false),
            Some(Err(error)) => Err(error),
            None => read_account_fields(&ui),
        }
    };
    match result {
        Ok(accounts) => {
            close_dialog();
            merge(accounts);
        }
        Err(error) => {
            ui.set_account_preview(SharedString::new());
            ui.set_dialog_error(error.0.into());
        }
    }
}

/// Reads the accounts entered in the add-account dialog, without adding them.
pub(crate) fn read_account_fields(ui: &AppWindow) -> otp::Result<Vec<Account>> {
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
        })
        .map(|a| vec![a])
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

pub(crate) fn show_verified(result: Result<Vec<Account>, String>) {
    let ui = window();
    match result {
        Ok(accounts) => {
            ui.set_dialog_error(SharedString::new());
            ui.set_account_preview(imports::preview(&accounts, unix_now()).into());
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
                return show_verified(result);
            }
            match result {
                Ok(accounts) => {
                    close_dialog();
                    merge(accounts);
                }
                Err(message) => ui.set_dialog_error(message.into()),
            }
        },
    );
}

/// Reads a QR code pasted as a `data:image/...;base64,...` address.
pub(crate) fn read_data_image(address: &str) -> otp::Result<Vec<Account>> {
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
            let ui = window();
            ui.set_dialog_busy(false);
            match result {
                Ok(accounts) => {
                    close_dialog();
                    merge(accounts);
                }
                Err(message) => ui.set_dialog_error(message.into()),
            }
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
            match result {
                Ok(accounts) => {
                    close_dialog();
                    merge(accounts);
                }
                Err(message) => ui.set_dialog_error(message.into()),
            }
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

    if mode == PasswordMode::Reveal {
        let data = match with(|app| app.vault.as_ref().map(Vault::read)) {
            Some(Ok(data)) => data,
            _ => {
                ui.set_dialog_busy(false);
                ui.set_dialog_error("Could not access the vault.".into());
                return;
            }
        };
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
            ui.set_dialog_error("Could not access the vault. Check the file and try again.".into());
            return;
        }
    };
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
                let accounts = app.accounts.clone();
                app.vault.as_mut().map(|v| v.store(&accounts, key))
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
