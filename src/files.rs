//! Importing accounts from files, and saving backups and exports.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::otp::{self, Account};
use slint::ComponentHandle;

use crate::{DialogKind, PasswordMode, imports, merge, notice, open_dialog, vault, window, with};

pub fn file_dialog(title: &str) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new().set_title(title);
    match with(|app| app.ui.upgrade()) {
        Some(ui) => dialog.set_parent(&ui.window().window_handle()),
        None => dialog,
    }
}

/// Reads a file of at most `limit` bytes. Errors are messages to show.
pub fn read_limited(
    path: &Path,
    limit: u64,
    too_large: &str,
    failed: &str,
) -> Result<Vec<u8>, String> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() > limit => Err(too_large.to_owned()),
        Ok(_) => fs::read(path).map_err(|_| failed.to_owned()),
        Err(_) => Err(failed.to_owned()),
    }
}

pub fn import_links() {
    let Some(path) = file_dialog("Import setup links")
        .add_filter("Setup links", &["txt"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    const FAILED: &str = "Could not import that file.";
    let result = read_limited(
        &path,
        2 * 1024 * 1024,
        "Choose a text file under 2 MB.",
        FAILED,
    )
    .and_then(|bytes| String::from_utf8(bytes).map_err(|_| FAILED.to_owned()))
    .and_then(|text| imports::read_setup_links(&text).map_err(|e| e.0));
    match result {
        Ok(accounts) => merge(accounts),
        Err(message) => notice(&message),
    }
}

/// Gives backup accounts new ids, so they never collide with existing ones.
pub fn from_backup(accounts: Vec<Account>) -> Vec<Account> {
    accounts
        .into_iter()
        .map(|mut a| {
            a.id = otp::new_account_id();
            a
        })
        .collect()
}

pub fn import_backup() {
    let Some(path) = file_dialog("Import encrypted backup")
        .add_filter("Vault backups", &["vault"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    let data = match read_limited(
        &path,
        8 * 1024 * 1024,
        "Choose a vault backup under 8 MB.",
        "Could not import that backup.",
    ) {
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
        Err(message) => return notice(&message),
    };
    if vault::opens_without_password(&data) {
        match vault::decrypt(&data, "") {
            Ok((accounts, _)) => merge(from_backup(accounts)),
            Err(error) => notice(error.message(true)),
        }
        return;
    }
    with(|app| app.backup = Some(data));
    window().set_password_mode(PasswordMode::Backup);
    open_dialog(DialogKind::Password);
}

pub fn save_location(title: &str, name: &str) -> Option<PathBuf> {
    file_dialog(title).set_file_name(name).save_file()
}

/// Writes secrets as plain text. On Linux and macOS a new file is readable only by its
/// owner; Windows folders already limit who can read what is in them.
pub fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

pub fn save_backup() {
    let Some(vault_path) = with(|app| app.vault.as_ref().map(|v| v.path().to_owned())) else {
        return;
    };
    let Some(path) = save_location("Save encrypted backup", "authenticator-backup.vault") else {
        return;
    };
    if vault::is_vault_file(&vault_path, &path) {
        return notice("Choose a different file for the export.");
    }
    match fs::copy(&vault_path, &path) {
        Ok(_) => notice("Encrypted backup saved"),
        Err(_) => notice("Could not save the export."),
    }
}

pub fn export_links() {
    let Some(vault_path) = with(|app| app.vault.as_ref().map(|v| v.path().to_owned())) else {
        return;
    };
    // Accounts with their own password stay encrypted and are left out.
    let (text, skipped) = with(|app| {
        let mut text = String::new();
        let mut skipped = Vec::new();
        for account in &app.accounts {
            if account.locked.is_some() {
                skipped.push(account.title().to_owned());
            } else {
                text.push_str(&(account.to_uri() + "\n"));
            }
        }
        (text, skipped)
    });
    if text.is_empty() && !skipped.is_empty() {
        return notice("Every account has its own password, so there is nothing to export.");
    }
    let Some(path) = save_location("Export setup links", "authenticator-accounts.txt") else {
        return;
    };
    if vault::is_vault_file(&vault_path, &path) {
        return notice("Choose a different file for the export.");
    }
    match write_private(&path, &text) {
        Ok(()) if skipped.is_empty() => notice("Setup links exported"),
        Ok(()) => notice(&format!(
            "Setup links exported. Skipped accounts with their own password: {}.",
            skipped.join(", ")
        )),
        Err(_) => notice("Could not save the export."),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn only_the_owner_can_read_exports() {
        let path = std::env::temp_dir().join(otp::new_account_id());
        write_private(&path, "a longer text").unwrap();
        write_private(&path, "secret").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "secret");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        fs::remove_file(path).unwrap();
    }
}
