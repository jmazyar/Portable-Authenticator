//! The recovery-codes dialog: backup codes a service gives out, kept with each account.

use slint::{ModelRc, SharedString, VecModel};

use crate::files::{file_dialog, read_limited, save_location, write_private};
use crate::otp::{self, Account, RecoveryCode};
use crate::{
    DialogKind, RecoveryRow, copy_to_clipboard, find_account, open_dialog, save, window, with,
};

/// The account as the dialog and a saved file name it: "GitHub · alex", or "alex".
fn label(account: &Account) -> String {
    if account.issuer.is_empty() {
        account.name.clone()
    } else {
        format!("{} · {}", account.issuer, account.name)
    }
}

pub fn open_recovery(account: &Account) {
    with(|app| app.editing = Some(account.id.clone()));
    let ui = window();
    ui.set_recovery_account(label(account).into());
    ui.set_recovery_input(SharedString::new());
    ui.set_recovery_status(SharedString::new());
    show_recovery_codes();
    open_dialog(DialogKind::Recovery);
}

/// The account whose recovery codes are open.
fn recovery_account() -> Option<Account> {
    let account = find_account(&with(|app| app.editing.clone())?)?;
    Some(crate::protect::view(&account).into_owned())
}

fn show_recovery_codes() {
    let rows: Vec<RecoveryRow> = recovery_account()
        .map(|account| {
            account
                .recovery
                .iter()
                .map(|c| RecoveryRow {
                    code: c.code.as_str().into(),
                    used: c.used,
                })
                .collect()
        })
        .unwrap_or_default();
    window().set_recovery_codes(ModelRc::new(VecModel::from(rows)));
}

/// Changes the open account's recovery codes and saves the vault.
pub fn update_recovery(change: impl FnOnce(&mut Vec<RecoveryCode>)) -> bool {
    let Some(id) = with(|app| app.editing.clone()) else {
        return false;
    };
    let mut accounts = with(|app| app.accounts.clone());
    let Some(account) = accounts.iter_mut().find(|a| a.id == id) else {
        return false;
    };
    if !crate::protect::change(account, |a| change(&mut a.recovery)) {
        return false;
    }
    let saved = save(accounts);
    show_recovery_codes();
    saved
}

pub fn add_recovery_codes(text: &str) {
    let ui = window();
    let codes = otp::read_recovery_codes(text);
    if codes.is_empty() {
        ui.set_dialog_error("No recovery codes were found in that text.".into());
        return;
    }
    let mut added = 0;
    let saved = update_recovery(|recovery| {
        for code in codes {
            if !recovery.iter().any(|c| c.code == code) {
                recovery.push(RecoveryCode { code, used: false });
                added += 1;
            }
        }
    });
    if !saved {
        ui.set_dialog_error("Could not save your changes.".into());
        return;
    }
    ui.set_dialog_error(SharedString::new());
    ui.set_recovery_input(SharedString::new());
    ui.set_recovery_status(
        match added {
            0 => "These codes are already saved.".to_owned(),
            1 => "1 recovery code added.".to_owned(),
            n => format!("{n} recovery codes added."),
        }
        .into(),
    );
}

pub fn import_recovery_codes() {
    let Some(path) = file_dialog("Import recovery codes")
        .add_filter("Text files", &["txt"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    const FAILED: &str = "Could not read that file.";
    match read_limited(&path, 1024 * 1024, "Choose a text file under 1 MB.", FAILED)
        .and_then(|bytes| String::from_utf8(bytes).map_err(|_| FAILED.to_owned()))
    {
        Ok(text) => add_recovery_codes(&text),
        Err(message) => window().set_dialog_error(message.into()),
    }
}

pub fn save_recovery_codes() {
    let Some(account) = recovery_account() else {
        return;
    };
    let name: String = account
        .title()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let Some(path) = save_location("Save recovery codes", &format!("{name}-recovery-codes.txt"))
    else {
        return;
    };
    let mut text = format!(
        "# Recovery codes for {}\n# Each code works once. Keep this file somewhere safe.\n\n",
        label(&account)
    );
    for code in &account.recovery {
        text.push_str(&code.code);
        text.push_str(if code.used { "  (used)\n" } else { "\n" });
    }
    let ui = window();
    match write_private(&path, &text) {
        Ok(()) => ui.set_recovery_status("Recovery codes saved to a text file.".into()),
        Err(_) => ui.set_dialog_error("Could not save the file.".into()),
    }
}

pub fn copy_recovery_code(index: usize) {
    let Some(code) = recovery_account().and_then(|a| a.recovery.get(index).cloned()) else {
        return;
    };
    let ui = window();
    if copy_to_clipboard(code.code) {
        ui.set_recovery_status(
            "Code copied. It is cleared from the clipboard after 30 seconds.".into(),
        );
    } else {
        ui.set_dialog_error("Could not copy the code.".into());
    }
}
