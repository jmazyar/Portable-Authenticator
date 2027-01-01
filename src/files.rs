//! Importing accounts from files, and saving backups and exports.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::otp::{self, Account};
use slint::ComponentHandle;
use zeroize::Zeroizing;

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
        .add_filter("Setup links and app exports", &["txt", "json", "2fas"])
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

/// Options that create a file readable and writable only by its owner on Linux and
/// macOS. Windows folders already limit who can read what is in them.
fn private_options() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Makes a file that already existed readable only by its owner on Linux and macOS.
/// Best effort: some drives, such as FAT-formatted USB sticks, can't change it.
fn make_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Writes secrets as plain text, readable only by the owner on Linux and macOS.
pub fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let mut file = private_options().open(path)?;
    make_private(path);
    file.write_all(text.as_bytes())
}

/// Replaces the file at `path` in one step, through a `.tmp` file beside it, so a crash
/// or a full drive never leaves it half written. The file is readable only by its owner
/// on Linux and macOS.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    let temporary = PathBuf::from(name);
    let result = write_synced(&temporary, bytes).and_then(|()| rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Writes a private file and waits until it is on the drive.
fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = private_options().open(path)?;
    make_private(path);
    file.write_all(bytes)?;
    file.sync_all()
}

/// Renames a file. On Windows, antivirus, indexing and cloud sync programs briefly hold
/// files they look at, so a failed rename is tried again a few times.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            result => return result,
        }
    }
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
    // An earlier backup of that name stays until the new one is complete.
    match fs::read(&vault_path).and_then(|data| write_atomic(&path, &data)) {
        Ok(()) => notice("Encrypted backup saved"),
        Err(_) => notice("Could not save the export."),
    }
}

pub fn export_links() {
    let Some(vault_path) = with(|app| app.vault.as_ref().map(|v| v.path().to_owned())) else {
        return;
    };
    // Accounts with their own password stay encrypted and are left out.
    let (text, skipped) = with(|app| {
        let mut text = Zeroizing::new(String::new());
        let mut skipped = Vec::new();
        for account in &app.accounts {
            if account.locked.is_some() {
                skipped.push(account.title().to_owned());
            } else {
                text.push_str(&Zeroizing::new(account.to_uri()));
                text.push('\n');
            }
        }
        (text, skipped)
    });
    if text.is_empty() {
        return notice(if skipped.is_empty() {
            "There are no accounts to export."
        } else {
            "Every account has its own password, so there is nothing to export."
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owner_can_read_exports() {
        let path = std::env::temp_dir().join(otp::new_account_id());
        fs::write(&path, "readable by anyone").unwrap();
        write_private(&path, "a longer text").unwrap();
        write_private(&path, "secret").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "secret");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn writes_atomically_without_leaving_a_temporary_file() {
        let dir = std::env::temp_dir().join(otp::new_account_id());
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, "old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert!(!dir.join("settings.json.tmp").exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(write_atomic(&dir.join("missing").join("file"), b"x").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
